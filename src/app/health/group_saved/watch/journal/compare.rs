use super::{PaneRequest, Watch, journal_range, *};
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
    Earlier(usize),
    Edit(JournalEdit),
    Capture(Request),
}

pub struct Request {
    pane: PaneRequest,
    before: usize,
    after: usize,
    window: JournalWindow,
}

#[derive(Default)]
pub(in crate::app::health::group_saved::watch) struct Draft {
    expanded: bool,
    before: Option<usize>,
    filters: JournalDraft,
}

impl Watch {
    fn earlier_rounds(&self, after: usize, endpoint: &str) -> Vec<(usize, LogRange)> {
        let watch = self.document.evidence();
        (1..after)
            .rev()
            .filter_map(|number| {
                watch
                    .journal_window(ArchiveSide::Before, number, endpoint, self.journal_window)
                    .ok()
                    .map(|range| (number, range))
            })
            .collect()
    }

    fn earlier_index(&self, earlier: &[(usize, LogRange)]) -> usize {
        earlier
            .iter()
            .position(|&(number, _)| Some(number) == self.journal_comparison.before)
            .unwrap_or(0)
    }

    pub(super) fn compare_round_controls(
        &self,
        visit: &Arc<()>,
        after: usize,
        pane: &PaneRequest,
        enabled: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let endpoint = pane.report.hosts()[pane.host].endpoint();
        let earlier = self.earlier_rounds(after, endpoint);
        let chosen = self.earlier_index(&earlier);
        let Some(&(before, before_range)) = earlier.get(chosen) else {
            return View::empty();
        };
        let Some(after_range) = journal_range(&pane.report, self.journal_window) else {
            return View::empty();
        };
        let expected = Arc::clone(visit);
        let send = move |action| {
            Message::Health(crate::app::health::Action::GroupSaved(
                GroupAction::WatchRoundJournalCompare(Arc::clone(&expected), action),
            ))
        };
        let expand = send.clone();
        let select = send.clone();
        let edits = send.clone();
        let capture = Request {
            pane: pane.clone(),
            before,
            after,
            window: self.journal_window,
        };
        let name = "Compare with earlier round";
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
                            .automation_name("Earlier watch journal round")
                            .items_source(
                                earlier.iter().map(|(number, _)| format!("Round {number}")),
                            )
                            .selected_index(Some(chosen))
                            .is_enabled(enabled)
                            .on_selection_changed(ctx.callback(move |index: Option<usize>| {
                                index
                                    .and_then(|index| earlier.get(index))
                                    .map_or(Message::ControlIdle, |&(number, _)| {
                                        select(Action::Earlier(number))
                                    })
                            })),
                        journal_window::overlap_notice(before_range, after_range),
                        journal_fields::controls(
                            filters,
                            journal_fields::Names {
                                source: "Earlier watch journal source",
                                severity: "Earlier watch journal severity",
                                unit: "Earlier watch journal service unit",
                            },
                            View::empty(),
                            enabled,
                            move |edit| edits(Action::Edit(edit)),
                            ctx,
                        ),
                        Button::new()
                            .style(ButtonStyle::Subtle)
                            .horizontal_alignment(HorizontalAlignment::Left)
                            .is_enabled(enabled && filters.valid())
                            .on_click(ctx.callback(move |_| {
                                send(Action::Capture(Request {
                                    pane: capture.pane.clone(),
                                    ..capture
                                }))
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
            Action::Earlier(round) => draft.before = Some(round),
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
        let earlier = watch.earlier_rounds(request.after, &endpoint);
        let Some(&(before, before_range)) = earlier.get(watch.earlier_index(&earlier)) else {
            return;
        };
        if before != request.before {
            return;
        }
        let Some(after_range) = journal_range(&request.pane.report, request.window) else {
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
        let targets = self
            .history_log_session(source.pane, source.generation)
            .ok_or_else(|| anyhow::anyhow!("The selected SSH pane is no longer connected"))
            .and_then(|session| {
                Ok([
                    session.health_target(source.generation)?,
                    session.health_target(source.generation)?,
                ])
            });
        self.compare_saved_health_journals(JournalOrigin::SingleWatch, targets, sources, ctx);
    }
}
