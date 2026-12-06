use super::{PaneRequest, Watch, *};
use crate::app::health::{
    group_saved::Action as GroupAction,
    journal_services::{Discovery, Scan, ViewState as ServiceView, Window},
    log_comparison::JournalOrigin,
    saved_logs::{JournalDraft, JournalEdit, JournalSourceKind},
};
use w11term::ssh::health::{
    Target,
    group::watch::evidence::comparison::ArchiveSide,
    log_snapshot::comparison::{CaptureSource, CaptureWatches},
};

pub enum Action {
    Expand(bool),
    Select(Selection),
    Edit(JournalEdit),
    Capture(Request),
    FindServices(Request),
    ChooseService(Request, String),
    ServicesFinished(Arc<()>, Scan),
}

pub struct Selection(Before);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Before {
    Earlier(usize),
    Peer(Connection),
}

#[derive(Clone)]
pub struct Request {
    pane: PaneRequest,
    before: Before,
    after: usize,
    window: JournalWindow,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Scope {
    before: Before,
    after: usize,
    connection: Connection,
    window: JournalWindow,
}

impl Request {
    fn scope(&self) -> Scope {
        Scope {
            before: self.before,
            after: self.after,
            connection: self.pane.source,
            window: self.window,
        }
    }
}

#[derive(Clone, Copy)]
struct Round {
    number: usize,
    range: LogRange,
    source: Connection,
}

#[derive(Default)]
pub(in crate::app::health::group_saved::watch) struct Draft {
    expanded: bool,
    before: Option<Before>,
    filters: JournalDraft,
    services: Discovery<Scope>,
}

impl Draft {
    pub(in crate::app::health::group_saved::watch) fn clear_services(&mut self) {
        self.services = Discovery::default();
    }

    pub(in crate::app::health::group_saved::watch) fn cancel_service_scan(&mut self) {
        self.services.cancel_pending();
    }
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
        let draft = &self.journal_comparison;
        let filters = &draft.filters;
        let service = match &capture {
            Some(request) if filters.source == JournalSourceKind::Service => {
                let find = send.clone();
                let choose = send.clone();
                let start = request.clone();
                let picked = request.clone();
                journal_fields::service_discovery(
                    draft.services.view(&request.scope()),
                    &filters.unit,
                    enabled,
                    move || find(Action::FindServices(start.clone())),
                    move |unit| choose(Action::ChooseService(picked.clone(), unit)),
                    ctx,
                )
            }
            _ => View::empty(),
        };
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
                            service,
                            enabled,
                            move |edit| edits(Action::Edit(edit)),
                            ctx,
                        ),
                        Button::new()
                            .style(ButtonStyle::Subtle)
                            .horizontal_alignment(HorizontalAlignment::Left)
                            .is_enabled(enabled && capture.is_some() && filters.valid())
                            .on_click(ctx.callback(move |_| {
                                capture.clone().map_or(Message::ControlIdle, |capture| {
                                    send(Action::Capture(capture))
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
        let action = match action {
            Action::Capture(request) => return self.capture_watch_rounds(visit, request, ctx),
            Action::FindServices(request) => {
                return self.find_watch_round_services(visit, request, ctx);
            }
            Action::ChooseService(request, unit) => {
                return self.choose_watch_round_service(visit, request, unit);
            }
            action => action,
        };
        let Some(watch) = self.saved_watch_mut(visit) else {
            return;
        };
        let draft = &mut watch.journal_comparison;
        match action {
            Action::Expand(expanded) => {
                draft.expanded = expanded;
                if !expanded {
                    draft.cancel_service_scan();
                }
            }
            Action::Select(Selection(before)) => {
                if draft.before != Some(before) {
                    draft.before = Some(before);
                    draft.clear_services();
                }
            }
            Action::Edit(edit) => {
                let source = draft.filters.source;
                draft.filters.edit(edit);
                if draft.filters.source != source {
                    draft.clear_services();
                }
            }
            Action::ServicesFinished(ticket, scan) => draft.services.finish(&ticket, scan),
            Action::Capture(_) | Action::FindServices(_) | Action::ChooseService(..) => {
                unreachable!()
            }
        }
    }

    fn resolve_watch_rounds(&mut self, visit: &Arc<()>, request: &Request) -> Option<[Round; 2]> {
        if !self.health.open || self.export.pending.is_some() {
            return None;
        }
        let source = request.pane.source;
        let endpoint = self.saved_watch_journal_endpoint(source)?;
        let peer = match request.before {
            Before::Earlier(_) => None,
            Before::Peer(peer) => Some((peer, self.saved_watch_journal_endpoint(peer)?)),
        };
        let active = journal_pane::preferred(None, self);
        let watch = self.saved_watch_mut(visit)?;
        let draft = &watch.journal_comparison;
        if watch.journal_pane.or(active) != Some(source)
            || watch.journal_window != request.window
            || !watch.matching_pane(&request.pane, &endpoint)
            || watch.journal_round().map(|(index, _)| index + 1) != Some(request.after)
            || !draft.expanded
        {
            return None;
        }
        let (before, before_range, before_source) = match peer {
            None => watch
                .preferred_earlier(&watch.earlier_rounds(request.after, &endpoint))
                .filter(|&(round, _)| Before::Earlier(round) == request.before)
                .map(|(round, range)| (round, range, source)),
            Some((peer, endpoint)) if draft.before == Some(request.before) => watch
                .peer_window(request.after, &request.pane, &endpoint)
                .map(|range| (request.after, range, peer)),
            Some(_) => None,
        }?;
        let after_range = watch.comparison_window(ArchiveSide::After, request.after, &endpoint)?;
        Some([
            Round {
                number: before,
                range: before_range,
                source: before_source,
            },
            Round {
                number: request.after,
                range: after_range,
                source,
            },
        ])
    }

    fn watch_round_targets(&self, [before, after]: [Round; 2]) -> anyhow::Result<[Target; 2]> {
        let target = |source: Connection| {
            self.history_log_session(source.pane, source.generation)
                .ok_or_else(|| anyhow::anyhow!("The selected SSH pane is no longer connected"))?
                .health_target(source.generation)
        };
        Ok([target(before.source)?, target(after.source)?])
    }

    fn capture_watch_rounds(
        &mut self,
        visit: &Arc<()>,
        request: Request,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(rounds) = self.resolve_watch_rounds(visit, &request) else {
            return;
        };
        let Some(watch) = self.saved_watch_mut(visit) else {
            return;
        };
        let draft = &mut watch.journal_comparison;
        if !draft.filters.valid() {
            return;
        }
        let [Some(before), Some(after)] =
            rounds.map(|round| watch.document.journal_provenance(round.number))
        else {
            return;
        };
        let choice = draft.filters.choice();
        let [before_window, after_window] = rounds;
        let sources =
            [(before, before_window.range), (after, after_window.range)].map(|(round, range)| {
                CaptureSource::WatchRoundJournal {
                    options: choice.options(draft.filters.severity, None, Some(range)),
                    round,
                }
            });
        draft.cancel_service_scan();
        let watches = CaptureWatches::Single(watch.document.clone());
        let targets = self.watch_round_targets(rounds);
        self.compare_saved_health_journals(
            JournalOrigin::SingleWatch,
            targets,
            sources,
            Some(watches),
            ctx,
        );
    }

    fn find_watch_round_services(
        &mut self,
        visit: &Arc<()>,
        request: Request,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(rounds) = self.resolve_watch_rounds(visit, &request) else {
            return;
        };
        let targets = self.watch_round_targets(rounds);
        let Some(watch) = self.saved_watch_mut(visit) else {
            return;
        };
        let draft = &mut watch.journal_comparison;
        if draft.filters.source != JournalSourceKind::Service {
            return;
        }
        let expected = Arc::clone(visit);
        draft.services.start(
            request.scope(),
            targets,
            rounds.map(|round| Window {
                range: round.range,
                boot: None,
            }),
            move |ticket, scan| {
                Message::Health(crate::app::health::Action::GroupSaved(
                    GroupAction::WatchRoundJournalCompare(
                        Arc::clone(&expected),
                        Action::ServicesFinished(ticket, scan),
                    ),
                ))
            },
            ctx,
        );
    }

    fn choose_watch_round_service(&mut self, visit: &Arc<()>, request: Request, unit: String) {
        if self.resolve_watch_rounds(visit, &request).is_some()
            && let Some(watch) = self.saved_watch_mut(visit)
        {
            let draft = &mut watch.journal_comparison;
            if draft.filters.source == JournalSourceKind::Service
                && matches!(draft.services.view(&request.scope()), ServiceView::Ready(scan) if scan.contains(&unit))
            {
                draft.filters.edit(JournalEdit::Unit(unit));
            }
        }
    }
}
