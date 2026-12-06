use super::*;
use crate::app::health::log_comparison::JournalOrigin;
use w11term::ssh::health::{
    JournalBootId, LogRange,
    log_snapshot::{
        capture::{Options, Source},
        comparison::CaptureSource,
    },
    saved::history::Side,
};

mod controls;
mod discovery;
pub(super) use controls::Draft;
pub(super) use discovery::Discovery as ServiceDiscovery;
pub use discovery::Scan as ServiceScan;

const LABELS: [&str; 2] = ["Journal around Before peak", "Journal around After peak"];

#[derive(Clone)]
pub struct Request {
    visit: Arc<()>,
    row: usize,
    position: usize,
    history: usize,
    connection: Connection,
}

#[derive(Clone)]
pub struct PairRequest {
    visit: Arc<()>,
    row: usize,
    order: [usize; 2],
    connections: [Connection; 2],
}

impl PairRequest {
    fn same_selection(&self, other: &Self) -> bool {
        self.row == other.row && self.order == other.order && self.connections == other.connections
    }
}

struct Target {
    connection: Connection,
    range: LogRange,
    boot: Option<JournalBootId>,
}

fn target(
    browser: &Browser,
    row: usize,
    history: usize,
    resolve: impl FnOnce((&str, &str, u16)) -> Option<Connection>,
) -> Option<Target> {
    let time = browser.rows[row].measurement.peaks[history]
        .as_ref()?
        .sampled_at;
    let side = [Side::Before, Side::After][history];
    let capture = browser.model.history(side);
    let connection = resolve(capture.endpoint_parts())?;
    let boot = match capture.boot_id.as_deref() {
        Some(id) => Some(JournalBootId::from_kernel_id(id)?),
        None => None,
    };
    Some(Target {
        connection,
        range: saved_logs::range_around(time)?,
        boot,
    })
}

fn pair(browser: &Browser, app: &TerminalApp, row: usize) -> Option<[Target; 2]> {
    let [before, after] = browser.order;
    let resolve = |endpoint: (&str, &str, u16)| app.peak_journal_connection(endpoint);
    Some([
        target(browser, row, before, resolve)?,
        target(browser, row, after, resolve)?,
    ])
}

fn choose_connection(
    active: Option<Connection>,
    mut matching: impl Iterator<Item = Connection>,
) -> Option<Connection> {
    active.or_else(|| {
        let first = matching.next()?;
        matching.next().is_none().then_some(first)
    })
}

pub(super) fn compare_controls(
    browser: &Browser,
    app: &TerminalApp,
    row: usize,
    enabled: bool,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    let Some(pair) = pair(browser, app, row) else {
        return View::empty();
    };
    let request = PairRequest {
        visit: browser.visit.clone(),
        row,
        order: browser.order,
        connections: pair.map(|target| target.connection),
    };
    let suggestions = browser.service_discovery.view(&request);
    controls::view(request, &browser.journal_draft, suggestions, enabled, ctx)
}

#[derive(Clone)]
pub enum CaptureChoice {
    Host(HostJournal),
    Service(String),
}

impl CaptureChoice {
    fn options(
        &self,
        severity: JournalSeverity,
        boot: Option<JournalBootId>,
        range: Option<LogRange>,
    ) -> Options {
        let boot = boot.map(|boot| boot.as_str().into());
        let source = match self {
            Self::Host(HostJournal::System) => Source::Journal { severity, boot },
            Self::Host(HostJournal::Kernel) => Source::Kernel { severity, boot },
            Self::Service(unit) => Source::Service {
                unit: unit.clone(),
                invocation: None,
                severity,
                boot,
            },
        };
        Options {
            source,
            range: range.map(Into::into),
            original_timestamps: false,
        }
    }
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
    let Some(target) = target(browser, row, history, |endpoint| {
        saved_logs::connection(session, endpoint)
    }) else {
        return View::empty();
    };
    View::component::<PeakMenu>(MenuInput {
        request: Request {
            visit: browser.visit.clone(),
            row,
            position,
            history,
            connection: target.connection,
        },
        enabled,
        sender: ctx.sender(),
    })
}

#[derive(Clone)]
struct MenuInput {
    request: Request,
    enabled: bool,
    sender: LocalSender<Message>,
}

impl PartialEq for MenuInput {
    fn eq(&self, other: &Self) -> bool {
        let (left, right) = (&self.request, &other.request);
        Arc::ptr_eq(&left.visit, &right.visit)
            && left.row == right.row
            && left.position == right.position
            && left.history == right.history
            && left.connection == right.connection
            && self.enabled == other.enabled
    }
}

struct PeakMenu;

impl Component for PeakMenu {
    type Input = MenuInput;
    type Message = ();

    fn create(_: &MenuInput, _: &ComponentContext<Self>) -> Self {
        Self
    }

    fn view(&self, input: &MenuInput, _: &mut ViewContext<Self>) -> View {
        let request = input.request.clone();
        Button::new()
            .horizontal_alignment(HorizontalAlignment::Left)
            .style(ButtonStyle::Subtle)
            .is_enabled(input.enabled)
            .content(LABELS[request.position])
            .menu(Menu::new(
                HostJournal::OPTIONS.map(|scope| MenuItem::item(scope.label(), scope.label())),
                input.sender.callback(move |label: String| {
                    HostJournal::OPTIONS
                        .into_iter()
                        .find(|scope| scope.label() == label)
                        .map_or(Message::ControlIdle, |scope| {
                            message(Action::OpenPeakJournal(request.clone(), scope))
                        })
                }),
            ))
    }
}

impl TerminalApp {
    fn peak_journal_sessions(&self) -> impl Iterator<Item = &Session> {
        self.tabs
            .entries()
            .iter()
            .filter_map(|entry| match &entry.value.page {
                Page::Terminal(live) => Some(live.session.as_ref()),
                _ => None,
            })
    }

    fn peak_journal_connection(&self, endpoint: (&str, &str, u16)) -> Option<Connection> {
        let active = self
            .triage_session()
            .and_then(|session| saved_logs::connection(session, endpoint));
        let matching = self
            .peak_journal_sessions()
            .filter_map(|session| saved_logs::connection(session, endpoint));
        choose_connection(active, matching)
    }

    fn matched_peak_journal_pair(&self, request: &PairRequest) -> Option<[Target; 2]> {
        let Some(saved::ViewState::HistoryComparison(State::Ready(browser))) = &self.health.saved
        else {
            return None;
        };
        if !self.health.open
            || self.export.pending.is_some()
            || !Arc::ptr_eq(&request.visit, &browser.visit)
            || browser.selected != Some(request.row)
            || browser.order != request.order
        {
            return None;
        }
        pair(browser, self, request.row)
            .filter(|pair| [pair[0].connection, pair[1].connection] == request.connections)
    }

    fn peak_journal_targets(
        &self,
        [before, after]: [Connection; 2],
    ) -> anyhow::Result<[w11term::ssh::health::Target; 2]> {
        let capture = |connection: Connection| {
            self.peak_journal_sessions()
                .find(|session| session.pane_id == connection.pane)
                .context("The matching SSH pane closed")?
                .health_target(connection.generation)
        };
        Ok([capture(before)?, capture(after)?])
    }

    pub(super) fn cancel_peak_service_discovery(&mut self) {
        if let Some(saved::ViewState::HistoryComparison(State::Ready(browser))) =
            &mut self.health.saved
        {
            browser.service_discovery.cancel_pending();
        }
    }

    pub(super) fn open_comparison_peak_journal_pair(
        &mut self,
        request: PairRequest,
        source: CaptureChoice,
        severity: JournalSeverity,
        ctx: &ComponentContext<Self>,
    ) {
        let Some(pair) = self.matched_peak_journal_pair(&request) else {
            return;
        };
        let windows = pair.map(|target| source.options(severity, target.boot, Some(target.range)));
        if windows.iter().any(|options| options.validate().is_err()) {
            return;
        }
        let targets = self.peak_journal_targets(request.connections);
        self.cancel_peak_service_discovery();
        self.compare_saved_health_journals(
            JournalOrigin::HealthPeaks,
            targets,
            windows.map(CaptureSource::PeakJournal),
            ctx,
        );
    }

    pub(super) fn open_comparison_peak_journal(&mut self, request: Request, scope: HostJournal) {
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
        let Some(target) = target(browser, request.row, request.history, |endpoint| {
            saved_logs::connection(session, endpoint)
        })
        .filter(|target| target.connection == request.connection) else {
            return;
        };
        let endpoint = browser.headers[request.history].endpoint.clone();
        self.cancel_peak_service_discovery();
        self.open_saved_health_logs(
            target.connection,
            endpoint,
            LogDestination::Host(scope).browser(
                target.range,
                "Back to history comparison",
                target.boot,
            ),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uses_the_active_match_or_one_unambiguous_background_connection() {
        let first = Connection {
            pane: 3,
            generation: 2,
        };
        let second = Connection {
            pane: 7,
            generation: 9,
        };
        assert!(choose_connection(None, std::iter::empty()).is_none());
        assert!(choose_connection(None, [first].into_iter()) == Some(first));
        assert!(choose_connection(None, [first, second].into_iter()).is_none());
        assert!(choose_connection(Some(second), [first, second].into_iter()) == Some(second));
    }
}
