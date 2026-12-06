use super::{Action, Verdict, Watch, *};
use w11term::ssh::health::{HostJournal, LogRange, group::comparison::SavedCheck};

mod compare;
pub use compare::Action as ComparisonAction;
pub(super) use compare::Draft as ComparisonDraft;

#[derive(Clone)]
pub struct PaneRequest {
    report: Arc<SavedCheck>,
    host: usize,
    source: Connection,
}

pub struct Request {
    pane: PaneRequest,
    window: JournalWindow,
    destination: LogDestination,
}

impl Watch {
    fn journal_round(&self) -> Option<(usize, &Verdict)> {
        if self.history.is_some() || self.opens_repeat_review() {
            return None;
        }
        if let Some(review) = &self.policy_review {
            if self.repeat_review.as_ref().is_some_and(Result::is_ok) {
                return None;
            }
            review.selected_verdict()
        } else {
            self.selected
                .as_ref()
                .map(|(round, verdict)| (*round, verdict))
        }
    }

    pub(super) fn journal_actions(
        &self,
        visit: &Arc<()>,
        app: &TerminalApp,
        enabled: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let Some((round, verdict)) = self.journal_round() else {
            return View::empty();
        };
        let report = verdict.report();
        if journal_range(report, self.journal_window).is_none() {
            return View::empty();
        }
        let choices = journal_pane::choices(app, |source, endpoint| {
            let host = verdict
                .journal_rows()
                .find(|&index| report.hosts()[index].matches_current_endpoint(endpoint))?;
            Some(PaneRequest {
                report: Arc::clone(report),
                host,
                source,
            })
        });
        let preferred = journal_pane::preferred(self.journal_pane, app);
        let selected = choices
            .iter()
            .position(|(_, request)| Some(request.source) == preferred);
        let title = selected
            .map(|index| {
                format!(
                    "Journal around this round · {}",
                    report.hosts()[choices[index].1.host].title()
                )
            })
            .unwrap_or_else(|| "Journal around this round".into());
        let controls = selected.map_or_else(
            || {
                caption(if choices.is_empty() {
                    "Open a matching SSH pane to read this round's journal."
                } else {
                    "Choose a connected SSH pane to read this round's journal."
                })
                .into()
            },
            |index| self.journal_controls(visit, round + 1, &choices[index].1, app, enabled, ctx),
        );
        let expected = Arc::clone(visit);
        StackPanel::new().spacing(2.0).children((
            caption(&title),
            journal_pane::picker(
                "Saved round journal SSH pane",
                choices,
                selected,
                enabled,
                move |request| {
                    Message::Health(super::super::super::Action::GroupSaved(
                        Action::WatchSelectJournalPane(Arc::clone(&expected), request),
                    ))
                },
                ctx,
            ),
            controls,
        ))
    }

    fn journal_controls(
        &self,
        visit: &Arc<()>,
        round: usize,
        pane: &PaneRequest,
        app: &TerminalApp,
        enabled: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let window = self.journal_window;
        let title = pane.report.hosts()[pane.host].title();
        let destinations = [
            (
                HostJournal::System.label(),
                LogDestination::Host(HostJournal::System),
            ),
            (
                HostJournal::Kernel.label(),
                LogDestination::Host(HostJournal::Kernel),
            ),
            ("Service journal", LogDestination::Service),
        ];
        let buttons = destinations.map(|(label, destination)| {
            let expected = Arc::clone(visit);
            let pane = pane.clone();
            Button::new()
                .style(ButtonStyle::Subtle)
                .automation_name(format!("{label} around this round for {title}"))
                .is_enabled(enabled)
                .on_click(ctx.callback(move |_| {
                    Message::Health(super::super::super::Action::GroupSaved(
                        Action::WatchJournal(
                            Arc::clone(&expected),
                            Request {
                                pane: pane.clone(),
                                window,
                                destination,
                            },
                        ),
                    ))
                }))
                .content(label)
        });
        let expected = Arc::clone(visit);
        StackPanel::new().spacing(2.0).children((
            journal_window::chooser(
                window,
                "Saved round journal window",
                enabled,
                move |window| {
                    Message::Health(super::super::super::Action::GroupSaved(
                        Action::WatchJournalWindow(Arc::clone(&expected), window),
                    ))
                },
                ctx,
            ),
            StackPanel::new()
                .orientation(Orientation::Horizontal)
                .spacing(4.0)
                .children(buttons),
            self.compare_round_controls(visit, round, pane, app, enabled, ctx),
        ))
    }

    fn matching_pane(&self, request: &PaneRequest, endpoint: &str) -> bool {
        let Some((_, verdict)) = self.journal_round() else {
            return false;
        };
        let report = verdict.report();
        Arc::ptr_eq(report, &request.report)
            && verdict.journal_rows().any(|index| index == request.host)
            && report.hosts()[request.host].matches_current_endpoint(endpoint)
    }
}

impl TerminalApp {
    pub(in crate::app::health::group_saved) fn select_saved_watch_journal_pane(
        &mut self,
        visit: &Arc<()>,
        request: PaneRequest,
    ) {
        if self.health.open
            && self.export.pending.is_none()
            && let Some(endpoint) = self.saved_watch_journal_endpoint(request.source)
            && let Some(watch) = self.saved_watch_mut(visit)
            && watch.matching_pane(&request, &endpoint)
            && watch.journal_pane != Some(request.source)
        {
            watch.journal_pane = Some(request.source);
            watch.journal_comparison.clear_services();
        }
    }

    fn saved_watch_journal_endpoint(&self, source: Connection) -> Option<String> {
        let session = self.history_log_session(source.pane, source.generation)?;
        journal_pane::live_source(session).map(|(_, endpoint)| endpoint)
    }

    pub(in crate::app::health::group_saved) fn open_saved_watch_round_journal(
        &mut self,
        visit: &Arc<()>,
        request: Request,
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
        let pinned = watch.journal_pane;
        if pinned.or(active) != Some(source)
            || watch.journal_window != request.window
            || !watch.matching_pane(&request.pane, &endpoint)
        {
            return;
        }
        let Some(range) = journal_range(&request.pane.report, request.window) else {
            return;
        };
        watch.journal_comparison.cancel_service_scan();
        self.open_saved_health_logs(
            source,
            safe_text(&endpoint),
            request
                .destination
                .interval_browser(range, "Back to watch round", None),
        );
        self.health.pinned_saved_log = pinned;
    }
}

fn journal_range(report: &SavedCheck, window: JournalWindow) -> Option<LogRange> {
    let time = chrono::DateTime::parse_from_rfc3339(report.current_completed_at()).ok()?;
    window.range(time)
}
