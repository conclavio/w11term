use super::{PaneRequest, Watch, *};
use crate::app::health::{
    group_saved::Action as GroupAction,
    log_comparison::JournalOrigin,
    saved_logs::{JournalDraft, JournalEdit},
};
use w11term::ssh::health::{
    group::watch::evidence::comparison::ArchiveSide, log_snapshot::comparison::CaptureSource,
};

pub enum Action {
    Expand(bool),
    Select(Selection),
    Edit(JournalEdit),
    Capture(Request),
}

pub struct Selection(Before);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Before {
    Earlier(usize),
    Peer(Connection),
}

pub struct Request {
    pane: PaneRequest,
    before: Before,
    after: usize,
    window: JournalWindow,
}

#[derive(Default)]
pub(in crate::app::health::group_saved::watch) struct Draft {
    expanded: bool,
    before: Option<Before>,
    filters: JournalDraft,
}

impl Watch {
    fn comparison_window(
        &self,
        side: ArchiveSide,
        round: usize,
        endpoint: &str,
    ) -> Option<LogRange> {
        self.document
            .evidence()
            .journal_window(side, round, endpoint, self.journal_window)
            .ok()
    }

    fn earlier_rounds(&self, after: usize, endpoint: &str) -> Vec<(usize, LogRange)> {
        (1..after)
            .rev()
            .filter_map(|number| {
                self.comparison_window(ArchiveSide::Before, number, endpoint)
                    .map(|range| (number, range))
            })
            .collect()
    }

    fn preferred_earlier(&self, earlier: &[(usize, LogRange)]) -> Option<(usize, LogRange)> {
        match self.journal_comparison.before {
            Some(Before::Peer(_)) => None,
            selected => earlier
                .iter()
                .find(|&&(number, _)| Some(Before::Earlier(number)) == selected)
                .or_else(|| earlier.first())
                .copied(),
        }
    }

    fn peer_window(&self, after: usize, pane: &PaneRequest, endpoint: &str) -> Option<LogRange> {
        if pane.report.hosts()[pane.host].matches_current_endpoint(endpoint) {
            return None;
        }
        self.comparison_window(ArchiveSide::Before, after, endpoint)
    }

    pub(super) fn compare_round_controls(
        &self,
        visit: &Arc<()>,
        after: usize,
        pane: &PaneRequest,
        app: &TerminalApp,
        enabled: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let endpoint = pane.report.hosts()[pane.host].endpoint();
        let Some(after_range) = self.comparison_window(ArchiveSide::After, after, endpoint) else {
            return View::empty();
        };
        let earlier = self.earlier_rounds(after, endpoint);
        let selected = match self.journal_comparison.before {
            peer @ Some(Before::Peer(_)) => peer,
            _ => self
                .preferred_earlier(&earlier)
                .map(|(round, _)| Before::Earlier(round)),
        };
        let peers = journal_pane::choices(app, |source, endpoint| {
            let range = self.peer_window(after, pane, endpoint)?;
            let label = format!(
                "Round {after} · {} · pane {}",
                safe_text(endpoint),
                source.pane
            );
            Some((label, Before::Peer(source), range))
        });
        let choices: Vec<_> = earlier
            .into_iter()
            .map(|(round, range)| (format!("Round {round}"), Before::Earlier(round), range))
            .chain(peers.into_iter().map(|(_, choice)| choice))
            .collect();
        if choices.is_empty() {
            return View::empty();
        }
        let chosen = choices
            .iter()
            .position(|(_, before, _)| Some(*before) == selected);
        let overlap = chosen
            .and_then(|index| match choices[index] {
                (_, Before::Earlier(_), range) => Some(range),
                _ => None,
            })
            .map_or_else(View::empty, |range| {
                journal_window::overlap_notice(range, after_range)
            });
        let expected = Arc::clone(visit);
        let send = move |action| {
            Message::Health(crate::app::health::Action::GroupSaved(
                GroupAction::WatchRoundJournalCompare(Arc::clone(&expected), action),
            ))
        };
        let expand = send.clone();
        let select = send.clone();
        let edits = send.clone();
        let capture = chosen.map(|index| Request {
            pane: pane.clone(),
            before: choices[index].1,
            after,
            window: self.journal_window,
        });
        let name = "Compare journals";
        let filters = &self.journal_comparison.filters;
        Expander::new()
            .automation_name(name)
            .horizontal_alignment(HorizontalAlignment::Stretch)
            .is_expanded(self.journal_comparison.expanded)
            .on_is_expanded_changed(ctx.callback(move |expanded| expand(Action::Expand(expanded))))
            .slots([
                SlotView::new(ExpanderSlot::Header, caption(name)),
                SlotView::new(
                    ExpanderSlot::Content,
                    StackPanel::new().spacing(4.0).children((
                        caption(&format!("After · Round {after}")),
                        ComboBox::new()
                            .automation_name("Before watch journal")
                            .placeholder_text("Choose an earlier round or another SSH host")
                            .items_source(choices.iter().map(|(label, _, _)| label.clone()))
                            .selected_index(chosen)
                            .is_enabled(enabled)
                            .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                                index
                                    .filter(|&index| Some(index) != chosen)
                                    .and_then(|index| choices.get(index))
                                    .map_or(Message::ControlIdle, |(_, before, _)| {
                                        select(Action::Select(Selection(*before)))
                                    })
                            })),
                        overlap,
                        journal_fields::controls(
                            filters,
                            journal_fields::Names {
                                source: "Round comparison journal source",
                                severity: "Round comparison journal severity",
                                unit: "Round comparison journal service unit",
                            },
                            View::empty(),
                            enabled,
                            move |edit| edits(Action::Edit(edit)),
                            ctx,
                        ),
                        Button::new()
                            .style(ButtonStyle::Subtle)
                            .horizontal_alignment(HorizontalAlignment::Left)
                            .is_enabled(enabled && capture.is_some() && filters.valid())
                            .on_click(ctx.callback(move |_| {
                                capture.as_ref().map_or(Message::ControlIdle, |capture| {
                                    send(Action::Capture(Request {
                                        pane: capture.pane.clone(),
                                        ..*capture
                                    }))
                                })
                            }))
                            .content("Compare round journals"),
                    )),
                ),
            ])
    }
}

impl TerminalApp {
    pub(in crate::app::health::group_saved) fn saved_watch_journal_comparison(
        &mut self,
        visit: &Arc<()>,
        action: Action,
        ctx: &ComponentContext<Self>,
    ) {
        if let Action::Capture(request) = action {
            return self.capture_watch_rounds(visit, request, ctx);
        }
        let Some(watch) = self.saved_watch_mut(visit) else {
            return;
        };
        let draft = &mut watch.journal_comparison;
        match action {
            Action::Expand(expanded) => draft.expanded = expanded,
            Action::Select(Selection(before)) => draft.before = Some(before),
            Action::Edit(edit) => draft.filters.edit(edit),
            Action::Capture(_) => unreachable!(),
        }
    }

    fn capture_watch_rounds(
        &mut self,
        visit: &Arc<()>,
        request: Request,
        ctx: &ComponentContext<Self>,
    ) {
        if !self.health.open || self.export.pending.is_some() {
            return;
        }
        let source = request.pane.source;
        let Some(endpoint) = self.saved_watch_journal_endpoint(source) else {
            return;
        };
        let peer = match request.before {
            Before::Earlier(_) => None,
            Before::Peer(peer) => {
                let Some(endpoint) = self.saved_watch_journal_endpoint(peer) else {
                    return;
                };
                Some((peer, endpoint))
            }
        };
        let active = journal_pane::preferred(None, self);
        let Some(watch) = self.saved_watch_mut(visit) else {
            return;
        };
        let draft = &watch.journal_comparison;
        if watch.journal_pane.or(active) != Some(source)
            || watch.journal_window != request.window
            || !watch.matching_pane(&request.pane, &endpoint)
            || watch.journal_round().map(|(index, _)| index + 1) != Some(request.after)
            || !draft.expanded
            || !draft.filters.valid()
        {
            return;
        }
        let Some((before, before_range, before_source)) = (match peer {
            None => watch
                .preferred_earlier(&watch.earlier_rounds(request.after, &endpoint))
                .filter(|&(round, _)| Before::Earlier(round) == request.before)
                .map(|(round, range)| (round, range, source)),
            Some((peer, endpoint)) if draft.before == Some(request.before) => watch
                .peer_window(request.after, &request.pane, &endpoint)
                .map(|range| (request.after, range, peer)),
            Some(_) => None,
        }) else {
            return;
        };
        let Some(after_range) =
            watch.comparison_window(ArchiveSide::After, request.after, &endpoint)
        else {
            return;
        };
        let choice = draft.filters.choice();
        let sources =
            [(before, before_range), (request.after, after_range)].map(|(round, range)| {
                CaptureSource::WatchRoundJournal {
                    options: choice.options(draft.filters.severity, None, Some(range)),
                    round,
                }
            });
        let target = |source: Connection| {
            self.history_log_session(source.pane, source.generation)
                .ok_or_else(|| anyhow::anyhow!("The selected SSH pane is no longer connected"))?
                .health_target(source.generation)
        };
        let targets = target(before_source).and_then(|before| Ok([before, target(source)?]));
        self.compare_saved_health_journals(JournalOrigin::SingleWatch, targets, sources, ctx);
    }
}
