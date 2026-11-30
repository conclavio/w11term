use super::*;
use crate::app::health::inventory::{Browser, Kind, SYSTEM_JOURNAL};
use w11term::ssh::health::LogRange;

const MENU: &str = "Logs around sample…";
const SERVICE: &str = "Service journal";
const DOCKER: &str = "Docker logs";
const HALF_WINDOW_SECONDS: i64 = 150;

pub struct Request {
    visit: Arc<()>,
    source: Connection,
    interval: usize,
    destination: Destination,
}

enum Destination {
    Inventory(Kind),
    SystemJournal,
}

pub(super) fn connection(session: &Session, endpoint: &Endpoint) -> Option<Connection> {
    let generation = session.health_connection_generation()?;
    let link = session.ssh_connection_at(generation)?;
    let (host, user, port, _) = link.verified_endpoint();
    endpoint.matches((host, user, port)).then_some(Connection {
        pane: session.pane_id,
        generation,
    })
}

pub(super) fn range_around(time: DateTime<FixedOffset>) -> Option<LogRange> {
    let second = time.timestamp();
    if second < 0 {
        return None;
    }
    let from = DateTime::from_timestamp((second - HALF_WINDOW_SECONDS).max(0), 0)?;
    let before = DateTime::from_timestamp(second + HALF_WINDOW_SECONDS, 0)?;
    LogRange::new(from, before).ok()
}

pub(super) fn button(
    source: Connection,
    interval: usize,
    visit: &Arc<()>,
    ctx: &ViewContext<TerminalApp>,
) -> View {
    View::component::<LogMenu>(MenuInput {
        source,
        interval,
        visit: visit.clone(),
        sender: ctx.sender(),
    })
}

#[derive(Clone)]
struct MenuInput {
    source: Connection,
    interval: usize,
    visit: Arc<()>,
    sender: LocalSender<Message>,
}

impl PartialEq for MenuInput {
    fn eq(&self, other: &Self) -> bool {
        self.source == other.source
            && self.interval == other.interval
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
            visit,
            sender,
        } = input.clone();
        Button::new()
            .automation_name(MENU)
            .horizontal_alignment(HorizontalAlignment::Left)
            .style(ButtonStyle::Subtle)
            .content(MENU)
            .menu(Menu::new(
                [
                    MenuItem::item("system", SYSTEM_JOURNAL),
                    MenuItem::item("service", SERVICE),
                    MenuItem::item("docker", DOCKER),
                ],
                sender.callback(move |label: String| {
                    let destination = match label.as_str() {
                        SYSTEM_JOURNAL => Destination::SystemJournal,
                        SERVICE => Destination::Inventory(Kind::Systemd),
                        DOCKER => Destination::Inventory(Kind::Docker),
                        _ => return Message::ControlIdle,
                    };
                    Message::Health(Action::SavedIntervalLogs(Request {
                        visit: visit.clone(),
                        source,
                        interval,
                        destination,
                    }))
                }),
            ))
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
            || self
                .triage_session()
                .and_then(|live| connection(live, &loaded.doc.endpoint))
                != Some(request.source)
        {
            return;
        }
        let Some(range) = loaded
            .doc
            .window
            .intervals()
            .nth(request.interval)
            .and_then(|(_, slot)| slot?.last_sampled_at)
            .and_then(range_around)
        else {
            return;
        };
        if self.health.connection != Some(request.source) {
            let endpoint = loaded.doc.endpoint.label();
            self.health.select(Some(request.source), Some(endpoint));
        }
        let Some(saved::ViewState::History(state)) = self.health.saved.take() else {
            return;
        };
        self.health.log_inspection = Some(state);
        let browser = match request.destination {
            Destination::SystemJournal => Browser::journal_for_interval(range),
            Destination::Inventory(kind) => Browser::for_interval(kind, range),
        };
        self.open_health_inventory(browser);
    }

    pub(in crate::app::health) fn return_from_health_interval_logs(&mut self) -> bool {
        let Some(mut state) = self.health.log_inspection.take() else {
            return false;
        };
        if let State::Ready { visit, .. } = &mut state {
            *visit = Arc::new(());
        }
        self.health.inventory = None;
        self.health.next_sample = None;
        self.health.saved = Some(saved::ViewState::History(state));
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let endpoint = Endpoint::new(("server.example", "Admin", 2222));
        assert!(endpoint.matches(("SERVER.example", "Admin", 2222)));
        assert!(!endpoint.matches(("SERVER.example", "admin", 2222)));
        assert!(!endpoint.matches(("SERVER.example", "Admin", 22)));
        assert!(!endpoint.matches(("other.example", "Admin", 2222)));
    }
}
