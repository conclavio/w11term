use super::*;
use crate::app::health::journal_services::Window;

impl TerminalApp {
    pub(in crate::app::health::history_comparison) fn find_peak_journal_services(
        &mut self,
        request: PairRequest,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(pair) = self.matched_peak_journal_pair(&request) else {
            return;
        };
        let targets = self.peak_journal_targets(request.connections);
        let Some(saved::ViewState::HistoryComparison(State::Ready(browser))) =
            &mut self.health.saved
        else {
            return;
        };
        browser.service_discovery.start(
            request,
            targets,
            pair.map(|target| Window {
                range: target.range,
                boot: target.boot,
            }),
            |ticket, scan| message(Action::PeakServicesFinished(ticket, scan)),
            ctx,
        );
    }
}
