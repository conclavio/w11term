use super::{Action, Verdict, Watch, *};
use w11term::ssh::health::{HostJournal, LogRange, group::comparison::SavedCheck};

pub struct Request {
    report: Arc<SavedCheck>,
    host: usize,
    source: Connection,
    window: JournalWindow,
    destination: LogDestination,
}

impl Watch {
    fn journal_verdict(&self) -> Option<&Verdict> {
        if self.history.is_some() || self.opens_repeat_review() {
            return None;
        }
        if let Some(review) = &self.policy_review {
            if self.repeat_review.as_ref().is_some_and(Result::is_ok) {
                return None;
            }
            review.selected_verdict()
        } else {
            self.selected.as_ref().map(|(_, verdict)| verdict)
        }
    }

    pub(super) fn journal_actions(
        &self,
        visit: &Arc<()>,
        session: Option<&Session>,
        enabled: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let Some((verdict, (source, endpoint))) =
            self.journal_verdict().zip(session.and_then(live_source))
        else {
            return View::empty();
        };
        let report = verdict.report();
        let Some(host) = verdict
            .journal_rows()
            .find(|&index| report.hosts()[index].matches_current_endpoint(&endpoint))
        else {
            return View::empty();
        };
        let window = self.journal_window;
        if journal_range(report, window).is_none() {
            return View::empty();
        }
        let title = report.hosts()[host].title();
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
            let report = Arc::clone(report);
            Button::new()
                .style(ButtonStyle::Subtle)
                .automation_name(format!("{label} around this round for {title}"))
                .is_enabled(enabled)
                .on_click(ctx.callback(move |_| {
                    Message::Health(super::super::super::Action::GroupSaved(
                        Action::WatchJournal(
                            Arc::clone(&expected),
                            Request {
                                report: Arc::clone(&report),
                                host,
                                source,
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
            caption(&format!("Journal around this round · {title}")),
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
        ))
    }
}

impl TerminalApp {
    pub(in crate::app::health::group_saved) fn open_saved_watch_round_journal(
        &mut self,
        visit: &Arc<()>,
        request: Request,
    ) {
        if !self.health.open || self.export.pending.is_some() {
            return;
        }
        let Some((source, endpoint)) = self.triage_session().and_then(live_source) else {
            return;
        };
        if source != request.source {
            return;
        }
        let Some(verdict) = self
            .saved_watch_mut(visit)
            .filter(|watch| watch.journal_window == request.window)
            .and_then(|watch| watch.journal_verdict())
        else {
            return;
        };
        let report = verdict.report();
        if !Arc::ptr_eq(report, &request.report)
            || !verdict.journal_rows().any(|index| index == request.host)
            || !report.hosts()[request.host].matches_current_endpoint(&endpoint)
        {
            return;
        }
        let Some(range) = journal_range(report, request.window) else {
            return;
        };
        self.open_saved_health_logs(
            source,
            safe_text(&endpoint),
            request
                .destination
                .interval_browser(range, "Back to watch round", None),
        );
    }
}

pub(in crate::app::health::group_saved) fn live_source(
    session: &Session,
) -> Option<(Connection, String)> {
    let generation = session.health_connection_generation()?;
    let link = session.ssh_connection_at(generation)?;
    let (host, user, port, _) = link.verified_endpoint();
    Some((
        Connection {
            pane: session.pane_id,
            generation,
        },
        diagnostics::ssh_endpoint(user, host, port),
    ))
}

fn journal_range(report: &SavedCheck, window: JournalWindow) -> Option<LogRange> {
    let time = chrono::DateTime::parse_from_rfc3339(report.current_completed_at()).ok()?;
    window.range(time)
}
