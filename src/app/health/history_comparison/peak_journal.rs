use super::*;
use w11term::ssh::health::{JournalBootId, JournalFilter, LogRange, saved::history::Side};

const LABELS: [&str; 2] = ["Journal around Before peak", "Journal around After peak"];

pub struct Request {
    visit: Arc<()>,
    row: usize,
    position: usize,
    history: usize,
    connection: Connection,
}

struct Target {
    connection: Connection,
    range: LogRange,
    filter: JournalFilter,
}

fn target(browser: &Browser, session: &Session, row: usize, history: usize) -> Option<Target> {
    let time = browser.rows[row].measurement.peaks[history]
        .as_ref()?
        .sampled_at;
    let side = [Side::Before, Side::After][history];
    let capture = browser.model.history(side);
    let connection = saved_logs::connection(session, capture.endpoint_parts())?;
    let boot = match capture.boot_id.as_deref() {
        Some(id) => Some(JournalBootId::from_kernel_id(id)?),
        None => None,
    };
    Some(Target {
        connection,
        range: saved_logs::range_around(time)?,
        filter: JournalFilter {
            boot,
            ..JournalFilter::default()
        },
    })
}

pub(super) fn button(
    browser: &Browser,
    session: &Session,
    row: usize,
    position: usize,
    enabled: bool,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    let history = browser.order[position];
    let Some(target) = target(browser, session, row, history) else {
        return View::empty();
    };
    let visit = browser.visit.clone();
    Button::new()
        .horizontal_alignment(HorizontalAlignment::Left)
        .style(ButtonStyle::Subtle)
        .is_enabled(enabled)
        .on_click(ctx.callback(move |_| {
            message(Action::OpenPeakJournal(Request {
                visit: visit.clone(),
                row,
                position,
                history,
                connection: target.connection,
            }))
        }))
        .content(LABELS[position])
}

impl TerminalApp {
    pub(super) fn open_comparison_peak_journal(&mut self, request: Request) {
        let (Some(saved::ViewState::HistoryComparison(State::Ready(browser))), Some(session)) =
            (&self.health.saved, self.triage_session())
        else {
            return;
        };
        if !self.health.open
            || self.export.pending.is_some()
            || !Arc::ptr_eq(&request.visit, &browser.visit)
            || browser.selected != Some(request.row)
            || browser.order[request.position] != request.history
        {
            return;
        }
        let Some(target) = target(browser, session, request.row, request.history)
            .filter(|target| target.connection == request.connection)
        else {
            return;
        };
        let endpoint = browser.headers[request.history].endpoint.clone();
        self.open_saved_health_logs(
            target.connection,
            endpoint,
            inventory::Browser::historical_system_journal(
                target.range,
                "Back to history comparison",
                target.filter,
            ),
        );
    }
}
