use super::*;
use std::collections::BTreeMap;
use w11term::ssh::health::{JournalBootId, JournalServices, LogRange, Target};

const SUGGESTION_LIMIT: usize = 50;

pub(super) struct Window {
    pub(super) range: LogRange,
    pub(super) boot: Option<JournalBootId>,
}

#[derive(Default)]
pub(super) enum Discovery<Selection> {
    #[default]
    Idle,
    Pending {
        selection: Selection,
        ticket: Arc<()>,
        _cancel: [oneshot::Sender<()>; 2],
    },
    Ready(Selection, Arc<Scan>),
}

#[derive(Clone, PartialEq, Eq)]
pub(super) enum ViewState {
    Idle,
    Loading,
    Ready(Arc<Scan>),
}

#[derive(PartialEq, Eq)]
pub struct Scan {
    units: Vec<(String, &'static str)>,
    pub(super) notices: Vec<String>,
}

impl Scan {
    fn collect(results: [anyhow::Result<JournalServices>; 2]) -> Self {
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
                    diagnostics::safe_text(&format!("{error:#}"))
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

    pub(super) fn is_empty(&self) -> bool {
        self.units.is_empty()
    }

    pub(super) fn contains(&self, unit: &str) -> bool {
        self.units.iter().any(|(name, _)| name == unit)
    }

    pub(super) fn suggestions(&self, query: &str) -> (Vec<&(String, &'static str)>, bool) {
        let query = query.to_ascii_lowercase();
        let mut matches = self
            .units
            .iter()
            .filter(|(unit, _)| unit.to_ascii_lowercase().contains(&query));
        let choices = matches.by_ref().take(SUGGESTION_LIMIT).collect();
        (choices, matches.next().is_some())
    }
}

impl<Selection: Clone + PartialEq> Discovery<Selection> {
    pub(super) fn view(&self, selected: &Selection) -> ViewState {
        match self {
            Self::Pending { selection, .. } if selection == selected => ViewState::Loading,
            Self::Ready(selection, scan) if selection == selected => ViewState::Ready(scan.clone()),
            _ => ViewState::Idle,
        }
    }

    pub(super) fn start(
        &mut self,
        selection: Selection,
        targets: anyhow::Result<[Target; 2]>,
        windows: [Window; 2],
        finish: impl Fn(Arc<()>, Scan) -> Message + Send + 'static,
        ctx: &ComponentContext<TerminalApp>,
    ) {
        if self.view(&selection) == ViewState::Loading {
            return;
        }
        let [before, after] = match targets {
            Ok(targets) => targets,
            Err(error) => {
                *self = Self::Ready(selection, Arc::new(Scan::failed(&format!("{error:#}"))));
                return;
            }
        };
        let [
            (before_cancel, before_canceled),
            (after_cancel, after_canceled),
        ] = [oneshot::channel(), oneshot::channel()];
        let ticket = Arc::new(());
        *self = Self::Pending {
            selection,
            ticket: Arc::clone(&ticket),
            _cancel: [before_cancel, after_cancel],
        };
        let rejected = finish(
            Arc::clone(&ticket),
            Scan::failed("SSH journal worker unavailable"),
        );
        ctx.spawn_background_with_rejection(
            move |_| {
                let [before_window, after_window] = windows;
                let scan = Scan::collect([
                    before.journal_services_blocking(
                        before_window.range,
                        before_window.boot,
                        before_canceled,
                    ),
                    after.journal_services_blocking(
                        after_window.range,
                        after_window.boot,
                        after_canceled,
                    ),
                ]);
                finish(ticket, scan)
            },
            rejected,
        );
    }

    pub(super) fn finish(&mut self, ticket: &Arc<()>, scan: Scan) {
        if let Self::Pending {
            selection,
            ticket: pending,
            ..
        } = self
            && Arc::ptr_eq(pending, ticket)
        {
            *self = Self::Ready(selection.clone(), Arc::new(scan));
        }
    }

    pub(super) fn cancel_pending(&mut self) {
        if matches!(self, Self::Pending { .. }) {
            *self = Self::Idle;
        }
    }
}
