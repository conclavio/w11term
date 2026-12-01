use super::*;
use std::collections::BTreeMap;
use w11term::ssh::health::JournalServices;

#[derive(Default)]
pub(in crate::app::health::history_comparison) enum Discovery {
    #[default]
    Idle,
    Pending {
        request: PairRequest,
        ticket: Arc<()>,
        _cancel: [oneshot::Sender<()>; 2],
    },
    Ready(PairRequest, Arc<Scan>),
}

#[derive(Clone, PartialEq, Eq)]
pub(super) enum ViewState {
    Idle,
    Loading,
    Ready(Arc<Scan>),
}

#[derive(PartialEq, Eq)]
pub struct Scan {
    pub(super) units: Vec<(String, &'static str)>,
    pub(super) notices: Vec<String>,
}

impl Scan {
    fn collect(results: [Result<JournalServices, String>; 2]) -> Self {
        let mut units = BTreeMap::<String, u8>::new();
        let mut notices = Vec::new();
        for (index, result) in results.into_iter().enumerate() {
            let side = ["Before", "After"][index];
            match result {
                Ok(result) => {
                    if result.capped {
                        notices.push(format!(
                            "{side} · Newest {} journal entries scanned",
                            result.scanned
                        ));
                    }
                    for unit in result.units {
                        *units.entry(unit.name().to_owned()).or_default() |= 1 << index;
                    }
                }
                Err(error) => notices.push(format!(
                    "{side} journal · {}",
                    diagnostics::safe_text(&error)
                )),
            }
        }
        Self {
            units: units
                .into_iter()
                .map(|(name, sides)| {
                    let label =
                        ["", "Seen in Before", "Seen in After", "Seen in both"][usize::from(sides)];
                    (name, label)
                })
                .collect(),
            notices,
        }
    }

    fn failed(error: &str) -> Self {
        Self {
            units: Vec::new(),
            notices: vec![diagnostics::safe_text(error)],
        }
    }
}

impl Discovery {
    pub(super) fn view(&self, request: &PairRequest) -> ViewState {
        match self {
            Self::Pending {
                request: current, ..
            } if current.same_selection(request) => ViewState::Loading,
            Self::Ready(current, scan) if current.same_selection(request) => {
                ViewState::Ready(scan.clone())
            }
            _ => ViewState::Idle,
        }
    }

    pub(in crate::app::health::history_comparison) fn finish(
        &mut self,
        ticket: &Arc<()>,
        scan: Scan,
    ) {
        if let Self::Pending {
            request,
            ticket: pending,
            ..
        } = self
            && Arc::ptr_eq(pending, ticket)
        {
            *self = Self::Ready(request.clone(), Arc::new(scan));
        }
    }

    pub(super) fn cancel_pending(&mut self) {
        if matches!(self, Self::Pending { .. }) {
            *self = Self::Idle;
        }
    }
}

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
        if browser.service_discovery.view(&request) == ViewState::Loading {
            return;
        }
        let targets = match targets {
            Ok(targets) => targets,
            Err(error) => {
                browser.service_discovery =
                    Discovery::Ready(request, Arc::new(Scan::failed(&format!("{error:#}"))));
                return;
            }
        };
        let [(before, before_canceled), (after, after_canceled)] =
            [oneshot::channel(), oneshot::channel()];
        let ticket = Arc::new(());
        browser.service_discovery = Discovery::Pending {
            request,
            ticket: ticket.clone(),
            _cancel: [before, after],
        };
        let rejected = message(Action::PeakServicesFinished(
            ticket.clone(),
            Scan::failed("SSH journal worker unavailable"),
        ));
        ctx.spawn_background_with_rejection(
            move |_| {
                let [before, after] = targets;
                let [before_scope, after_scope] = pair;
                let results = [
                    before.journal_services_blocking(
                        before_scope.range,
                        before_scope.boot,
                        before_canceled,
                    ),
                    after.journal_services_blocking(
                        after_scope.range,
                        after_scope.boot,
                        after_canceled,
                    ),
                ];
                let scan = Scan::collect(
                    results.map(|result| result.map_err(|error| format!("{error:#}"))),
                );
                message(Action::PeakServicesFinished(ticket, scan))
            },
            rejected,
        );
    }
}
