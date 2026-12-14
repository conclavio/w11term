use super::*;
use crate::app::health::{LogDestination, oom::Evidence};
use w11term::ssh::health::{HostJournal, JournalBootId, LogRange};

const MENU: &str = "Logs around sample…";
const BETWEEN: &str = "Logs between samples…";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Scope {
    Around(LogRange),
    Between { baseline: usize, range: LogRange },
}

impl Scope {
    fn from_view(window: &Window, inspection: Inspection) -> Option<Self> {
        let sample = |index| window.intervals().nth(index)?.1?.last_sampled_at;
        let selected = sample(inspection.selected)?;
        if let Some(baseline) = inspection.baseline
            && inspection.full_range
            && baseline != inspection.selected
            && let Some(pinned) = sample(baseline)
        {
            let (from, to) = if baseline < inspection.selected {
                (pinned, selected)
            } else {
                (selected, pinned)
            };
            if let Some(range) = between(from, to) {
                return Some(Self::Between { baseline, range });
            }
        }
        saved_logs::range_around(selected).map(Self::Around)
    }

    fn label(self) -> &'static str {
        match self {
            Self::Around(_) => MENU,
            Self::Between { .. } => BETWEEN,
        }
    }

    fn range(self) -> LogRange {
        match self {
            Self::Around(range) | Self::Between { range, .. } => range,
        }
    }
}

// History records each bucket's last observation, not the time of each peak.
// Include both boundary seconds. Clock jumps and imported timestamps must
// never broaden the probe beyond the normal five-minute sample window.
fn between(first: DateTime<FixedOffset>, last: DateTime<FixedOffset>) -> Option<LogRange> {
    if last < first || last.timestamp() - first.timestamp() >= 300 {
        return None;
    }
    LogRange::new(
        DateTime::from_timestamp(first.timestamp(), 0)?,
        DateTime::from_timestamp(last.timestamp().checked_add(1)?, 0)?,
    )
    .ok()
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Origin {
    connection: Connection,
    analysis: Option<TabId>,
}

impl Origin {
    pub(super) fn resolve(app: &TerminalApp, loaded: &Loaded) -> Option<Self> {
        let endpoint = loaded.doc.endpoint.parts();
        if let Some(active) = app.triage_session() {
            return Some(Self {
                connection: saved_logs::connection(active, endpoint)?,
                analysis: None,
            });
        }
        // Only the conversation for this open history may use a background
        // pane. Resolve the verified endpoint again when the menu fires.
        let tab = app.interval_analysis_tab(&loaded.analysis)?;
        let connection = app.saved_log_connection(endpoint)?;
        app.analysis_source(connection.pane, connection.generation)?;
        Some(Self {
            connection,
            analysis: Some(tab),
        })
    }
}

pub struct Request {
    visit: Arc<()>,
    source: Origin,
    interval: usize,
    destination: Destination,
}

enum Destination {
    History(LogDestination, Scope),
    OomIncrease,
}

pub(super) fn oom_button(
    source: Origin,
    interval: usize,
    visit: &Arc<()>,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    let visit = visit.clone();
    Button::new()
        .horizontal_alignment(HorizontalAlignment::Left)
        .style(ButtonStyle::Subtle)
        .on_click(ctx.callback(move |_| {
            Message::Health(Action::SavedIntervalLogs(Request {
                visit: visit.clone(),
                source,
                interval,
                destination: Destination::OomIncrease,
            }))
        }))
        .content("Kernel journal for this OOM increase")
}

pub(super) fn button(
    source: Origin,
    window: &Window,
    inspection: Inspection,
    visit: &Arc<()>,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    let Some(scope) = Scope::from_view(window, inspection) else {
        return View::empty();
    };
    View::component::<LogMenu>(MenuInput {
        source,
        interval: inspection.selected,
        scope,
        visit: visit.clone(),
        sender: ctx.sender(),
    })
}

#[derive(Clone)]
struct MenuInput {
    source: Origin,
    interval: usize,
    scope: Scope,
    visit: Arc<()>,
    sender: LocalSender<Message>,
}

impl PartialEq for MenuInput {
    fn eq(&self, other: &Self) -> bool {
        self.source == other.source
            && self.interval == other.interval
            && self.scope == other.scope
            && Arc::ptr_eq(&self.visit, &other.visit)
    }
}

struct LogMenu;

impl Component for LogMenu {
    type Input = MenuInput;
    type Message = ();

    fn create(_: &MenuInput, _: &ComponentContext<Self>) -> Self {
        Self
    }

    fn view(&self, input: &MenuInput, _: &mut ViewContext<Self>) -> View {
        let MenuInput {
            source,
            interval,
            scope,
            visit,
            sender,
        } = input.clone();
        Button::new()
            .automation_name(scope.label())
            .horizontal_alignment(HorizontalAlignment::Left)
            .style(ButtonStyle::Subtle)
            .content(scope.label())
            .menu(LogDestination::menu(sender, move |destination| {
                Message::Health(Action::SavedIntervalLogs(Request {
                    visit: visit.clone(),
                    source,
                    interval,
                    destination: Destination::History(destination, scope),
                }))
            }))
    }
}

impl TerminalApp {
    pub(in crate::app::health) fn open_health_interval_logs(&mut self, request: Request) {
        let Some(saved::ViewState::History(State::Ready {
            visit,
            loaded,
            inspection,
            baseline_picker: None,
            ..
        })) = &self.health.saved
        else {
            return;
        };
        if !self.health.open
            || self.export.pending.is_some()
            || !Arc::ptr_eq(visit, &request.visit)
            || inspection.selected != request.interval
            || Origin::resolve(self, loaded) != Some(request.source)
        {
            return;
        }
        let Some(slot) = loaded
            .doc
            .window
            .intervals()
            .nth(request.interval)
            .and_then(|(_, slot)| slot)
        else {
            return;
        };
        let boot = loaded
            .doc
            .window
            .boot_id
            .as_deref()
            .and_then(JournalBootId::from_kernel_id);
        let (destination, range) = match request.destination {
            Destination::History(destination, scope) => {
                if Scope::from_view(&loaded.doc.window, *inspection) != Some(scope) {
                    return;
                }
                (destination, Some(scope.range()))
            }
            Destination::OomIncrease if boot.is_some() => (
                LogDestination::Host(HostJournal::Kernel),
                slot.oom_increase.and_then(OomIncrease::range),
            ),
            Destination::OomIncrease => return,
        };
        let Some(range) = range else { return };
        let evidence = match request.destination {
            Destination::OomIncrease => {
                loaded
                    .evidence_history()
                    .zip(boot.clone())
                    .map(|(history, boot)| Evidence {
                        history,
                        age: (SLOTS - 1 - request.interval) as u64 * POLL.as_secs(),
                        boot,
                        range,
                    })
            }
            Destination::History(..) => None,
        };
        self.open_saved_health_logs(
            request.source.connection,
            loaded.doc.endpoint.label(),
            destination
                .interval_browser(range, "Back to interval", boot)
                .with_oom_evidence(evidence),
        );
        if request.source.analysis.is_some() {
            self.health.pinned_saved_log = Some(request.source.connection);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn range_uses_both_sample_seconds_even_when_local_clocks_go_back() {
        let first = DateTime::parse_from_rfc3339("2026-11-01T01:59:59.910-07:00").unwrap();
        let last = DateTime::parse_from_rfc3339("2026-11-01T01:00:09-08:00").unwrap();
        let (from, before) = between(first, last).unwrap().bounds();
        assert_eq!(from.timestamp(), first.timestamp());
        assert_eq!(before.timestamp(), last.timestamp() + 1);
        assert_eq!((before - from).num_seconds(), 11);
        assert!(between(last, first).is_none());
        assert!(between(first, first + chrono::Duration::seconds(300)).is_none());
        assert!(between(first, first + chrono::Duration::seconds(299)).is_some());
    }

    #[test]
    fn full_range_requires_two_different_measured_endpoints_and_preserves_gaps() {
        let mut history = History::default();
        let start = Instant::now();
        let time = DateTime::parse_from_rfc3339("2026-01-01T00:07:30.700Z").unwrap();
        for i in [0, 2] {
            history.advance(start + POLL * i, 100 + u64::from(i) * 5);
            history.add(Some(12), std::iter::empty(), MemoryUsage::default());
            history.current_slot().unwrap().last_sampled_at =
                Some(time + chrono::Duration::seconds(i64::from(i) * 5));
        }
        let window = history.window();
        let mut view = Inspection {
            baseline: Some(SLOTS - 1),
            selected: SLOTS - 3,
            full_range: true,
            changes_only: true,
        };
        let scope = Scope::from_view(&window, view).unwrap();
        assert_eq!(scope.label(), BETWEEN);
        let expected = between(time, time + chrono::Duration::seconds(10)).unwrap();
        assert_eq!(scope.range(), expected);
        view.baseline = Some(SLOTS - 3);
        assert_eq!(Scope::from_view(&window, view).unwrap().label(), MENU);
        view.selected = SLOTS - 2;
        assert!(Scope::from_view(&window, view).is_none());
        view.selected = SLOTS - 1;
        assert_eq!(Scope::from_view(&window, view).unwrap().range(), expected);
        view.full_range = false;
        assert_eq!(Scope::from_view(&window, view).unwrap().label(), MENU);
    }
}
