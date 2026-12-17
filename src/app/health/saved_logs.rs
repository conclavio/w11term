use super::*;
use chrono::{DateTime, FixedOffset};
pub use w11term::ssh::health::log_snapshot::capture::JournalChoice;
use w11term::ssh::health::{HostJournal, LogRange};

pub enum JournalEdit {
    Source(Option<usize>),
    Unit(String),
    Severity(Option<usize>),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum JournalSourceKind {
    Host(HostJournal),
    Service,
}

impl JournalSourceKind {
    pub(super) const OPTIONS: [Self; 3] = [
        Self::Host(HostJournal::System),
        Self::Host(HostJournal::Kernel),
        Self::Service,
    ];

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Host(scope) => scope.label(),
            Self::Service => "Service journal",
        }
    }
}

pub(super) struct JournalDraft {
    pub(super) source: JournalSourceKind,
    pub(super) unit: String,
    pub(super) severity: JournalSeverity,
}

impl Default for JournalDraft {
    fn default() -> Self {
        Self {
            source: JournalSourceKind::Host(HostJournal::System),
            unit: String::new(),
            severity: JournalSeverity::default(),
        }
    }
}

impl JournalDraft {
    pub(super) fn valid(&self) -> bool {
        self.choice()
            .options(self.severity, None, None)
            .validate()
            .is_ok()
    }

    pub(super) fn edit(&mut self, edit: JournalEdit) {
        match edit {
            JournalEdit::Source(index) => {
                if let Some(source) = index.and_then(|index| JournalSourceKind::OPTIONS.get(index))
                {
                    self.source = *source;
                }
            }
            JournalEdit::Unit(unit) => self.unit = unit,
            JournalEdit::Severity(index) => {
                if let Some(severity) = index.and_then(|index| JournalSeverity::OPTIONS.get(index))
                {
                    self.severity = *severity;
                }
            }
        }
    }

    pub(super) fn choice(&self) -> JournalChoice {
        match self.source {
            JournalSourceKind::Host(scope) => scope.into(),
            JournalSourceKind::Service => JournalChoice::Service {
                unit: self.unit.trim().into(),
            },
        }
    }
}

pub(super) fn connection(session: &Session, endpoint: (&str, &str, u16)) -> Option<Connection> {
    let generation = session.health_connection_generation()?;
    let link = session.ssh_connection_at(generation)?;
    let (host, user, port, _) = link.verified_endpoint();
    same_endpoint(endpoint, (host, user, port)).then_some(Connection {
        pane: session.pane_id,
        generation,
    })
}

fn same_endpoint((host, user, port): (&str, &str, u16), other: (&str, &str, u16)) -> bool {
    host.eq_ignore_ascii_case(other.0) && user == other.1 && port == other.2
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

// Use actual observation times from the recording in scheduled order.
// Include both boundary seconds. Clock jumps and imported timestamps must
// never broaden the probe beyond the normal five-minute sample window.
pub(super) fn range_between(
    first: DateTime<FixedOffset>,
    last: DateTime<FixedOffset>,
) -> Option<LogRange> {
    if last < first || last.timestamp() - first.timestamp() >= 300 {
        return None;
    }
    LogRange::new(
        DateTime::from_timestamp(first.timestamp(), 0)?,
        DateTime::from_timestamp(last.timestamp().checked_add(1)?, 0)?,
    )
    .ok()
}

pub(super) fn range_around(time: DateTime<FixedOffset>) -> Option<LogRange> {
    LogRange::around_sample(time)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Peak {
    pub(super) label: &'static str,
    pub(super) source: Connection,
    pub(super) range: LogRange,
}

pub struct PeakRequest {
    visit: Arc<()>,
    peak: Peak,
    scope: JournalSourceKind,
    menu: JournalMenu,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum JournalMenu {
    Summary(&'static str),
    StorageInterval(usize),
    MemorySample(usize),
}

pub(super) fn journal_button(
    menu: JournalMenu,
    visit: &Arc<()>,
    peaks: Vec<Peak>,
    enabled: bool,
    ctx: &ViewContext<TerminalApp>,
) -> Option<View> {
    (!peaks.is_empty()).then(|| {
        View::component::<PeakMenu>(PeakInput {
            menu,
            visit: visit.clone(),
            peaks,
            enabled,
            sender: ctx.sender(),
        })
    })
}

#[derive(Clone)]
struct PeakInput {
    menu: JournalMenu,
    visit: Arc<()>,
    peaks: Vec<Peak>,
    enabled: bool,
    sender: LocalSender<Message>,
}

impl PartialEq for PeakInput {
    fn eq(&self, other: &Self) -> bool {
        self.menu == other.menu
            && Arc::ptr_eq(&self.visit, &other.visit)
            && self.peaks == other.peaks
            && self.enabled == other.enabled
    }
}

struct PeakMenu;

impl Component for PeakMenu {
    type Input = PeakInput;
    type Message = ();

    fn create(_: &PeakInput, _: &ComponentContext<Self>) -> Self {
        Self
    }

    fn view(&self, input: &PeakInput, _: &mut ViewContext<Self>) -> View {
        let choices: Vec<_> = input
            .peaks
            .iter()
            .flat_map(|&peak| {
                JournalSourceKind::OPTIONS
                    .map(|scope| (format!("{} · {}", peak.label, scope.label()), peak, scope))
            })
            .collect();
        let items = choices
            .iter()
            .map(|(label, _, _)| MenuItem::item(label.clone(), label.clone()));
        let items: Vec<_> = items.collect();
        let visit = input.visit.clone();
        let menu = input.menu;
        let select = input.sender.callback(move |label: String| {
            let Some((_, peak, scope)) = choices.iter().find(|(choice, _, _)| *choice == label)
            else {
                return Message::ControlIdle;
            };
            Message::Health(Action::SavedPeakJournal(PeakRequest {
                visit: visit.clone(),
                peak: *peak,
                scope: *scope,
                menu,
            }))
        });
        let name = match menu {
            JournalMenu::Summary(title) => {
                return Button::new()
                    .automation_name(title)
                    .horizontal_alignment(HorizontalAlignment::Left)
                    .style(ButtonStyle::Subtle)
                    .is_enabled(input.enabled)
                    .content(title)
                    .menu(Menu::new(items, select));
            }
            JournalMenu::StorageInterval(slot) => format!(
                "Journal around storage interval · {}",
                process_storage_history::bucket_age(slot)
            ),
            JournalMenu::MemorySample(_) => "Journal around selected memory sample".to_owned(),
        };
        title_tools::button(&name)
            .width(32.0)
            .height(32.0)
            .is_enabled(input.enabled)
            .content(
                FontIcon::new()
                    .glyph("\u{e8a5}")
                    .tooltip_with(title_tools::below(name)),
            )
            .menu(Menu::new(items, select))
    }
}

impl TerminalApp {
    pub(super) fn open_saved_peak_journal(&mut self, request: PeakRequest) {
        if !self.health.open || self.export.pending.is_some() {
            return;
        }
        let (Some(state), Some(session)) = (&self.health.saved, self.triage_session()) else {
            return;
        };
        let (peaks, back) = match (state, request.menu) {
            (saved::ViewState::ProcessMemory(state), JournalMenu::Summary(_)) => {
                (state.journal_peaks(session), "Back to memory history")
            }
            (saved::ViewState::ProcessMemory(state), JournalMenu::MemorySample(index)) => (
                state.sample_journal(session, index),
                "Back to memory history",
            ),
            (saved::ViewState::ProcessStorageHistory(state), menu) => {
                let slot = match menu {
                    JournalMenu::StorageInterval(slot) => Some(slot),
                    JournalMenu::Summary(_) => None,
                    JournalMenu::MemorySample(_) => return,
                };
                (
                    state.journal_targets(session, slot),
                    "Back to storage history",
                )
            }
            _ => return,
        };
        let Some((visit, peaks)) = peaks else { return };
        if !Arc::ptr_eq(visit, &request.visit) || !peaks.contains(&request.peak) {
            return;
        }
        let Some(link) = session.ssh_connection_at(request.peak.source.generation) else {
            return;
        };
        let (host, user, port, _) = link.verified_endpoint();
        let endpoint = diagnostics::ssh_endpoint(
            &diagnostics::safe_text(user),
            &diagnostics::safe_text(host),
            port,
        );
        // Discover services from the recorded interval. A current PID lookup
        // could identify an unrelated process on a host that reused the PID.
        let destination = match request.scope {
            JournalSourceKind::Host(scope) => LogDestination::Host(scope),
            JournalSourceKind::Service => LogDestination::Service,
        };
        self.open_saved_health_logs(
            request.peak.source,
            endpoint,
            destination.interval_browser(request.peak.range, back, None),
        );
    }

    pub(super) fn saved_log_sessions(&self) -> impl Iterator<Item = &Session> {
        self.tabs
            .entries()
            .iter()
            .filter_map(|entry| match &entry.value.page {
                Page::Terminal(live) => Some(live.session.as_ref()),
                _ => None,
            })
    }

    pub(super) fn saved_log_connection(&self, endpoint: (&str, &str, u16)) -> Option<Connection> {
        let active = self
            .triage_session()
            .and_then(|session| connection(session, endpoint));
        let matching = self
            .saved_log_sessions()
            .filter_map(|session| connection(session, endpoint));
        choose_connection(active, matching)
    }

    pub(super) fn open_saved_health_logs(
        &mut self,
        source: Connection,
        endpoint: String,
        browser: inventory::Browser,
    ) {
        if self.health.connection != Some(source) {
            self.health.select(Some(source), Some(endpoint));
        }
        // A service's main process is owned by the inventory browser that
        // the journal temporarily replaces. Keep it for the return to I/O.
        if let Some(saved::ViewState::ProcessStorageHistory(
            process_storage_history::State::Watch { service, .. },
        )) = &mut self.health.saved
        {
            *service = self.health.inventory.take().map(Box::new);
        }
        self.health.log_inspection = self.health.saved.take();
        self.health.pinned_saved_log = None;
        self.open_health_inventory(browser);
    }

    pub(super) fn return_from_saved_health_logs(&mut self) -> bool {
        let Some(mut state) = self.health.log_inspection.take() else {
            return false;
        };
        self.health.pinned_saved_log = None;
        self.health.inventory = None;
        match &mut state {
            saved::ViewState::History(resource_history::saved_view::State::Ready {
                visit, ..
            }) => {
                *visit = Arc::new(());
            }
            saved::ViewState::HistoryComparison(state) => state.renew_log_visit(),
            saved::ViewState::ProcessMemory(state) => state.renew_log_visit(),
            saved::ViewState::ProcessStorageHistory(state) => {
                if let process_storage_history::State::Watch { service, .. } = state {
                    self.health.inventory = service.take().map(|browser| *browser);
                }
                state.renew_log_visit();
            }
            saved::ViewState::DockerUsage(state) => {
                self.health.inventory = state.return_from_sample_tool();
            }
            _ => {}
        }
        self.health.refresh_live_sample();
        self.health.saved = Some(state);
        true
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

    #[test]
    fn centers_the_range_on_the_selected_instant_across_a_repeated_hour() {
        let first = DateTime::parse_from_rfc3339("2026-11-01T01:30:00.950-07:00").unwrap();
        let second = DateTime::parse_from_rfc3339("2026-11-01T01:30:00.950-08:00").unwrap();
        let (from, before) = range_around(first).unwrap().bounds();
        assert_eq!(from.to_rfc3339(), "2026-11-01T08:27:30+00:00");
        assert_eq!(before.to_rfc3339(), "2026-11-01T08:32:30+00:00");
        let (other_from, other_before) = range_around(second).unwrap().bounds();
        assert_eq!((other_from - from).num_seconds(), 3600);
        assert_eq!((other_before - before).num_seconds(), 3600);
    }

    #[test]
    fn endpoint_matching_includes_account_and_port() {
        let endpoint = ("server.example", "Admin", 2222);
        assert!(same_endpoint(endpoint, ("SERVER.example", "Admin", 2222)));
        assert!(!same_endpoint(endpoint, ("SERVER.example", "admin", 2222)));
        assert!(!same_endpoint(endpoint, ("SERVER.example", "Admin", 22)));
        assert!(!same_endpoint(endpoint, ("other.example", "Admin", 2222)));
    }
}
