use super::*;
use chrono::{DateTime, FixedOffset};
use w11term::ssh::health::LogRange;

const HALF_WINDOW_SECONDS: i64 = 150;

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

pub(super) fn range_around(time: DateTime<FixedOffset>) -> Option<LogRange> {
    let second = time.timestamp();
    if second < 0 {
        return None;
    }
    let from = DateTime::from_timestamp((second - HALF_WINDOW_SECONDS).max(0), 0)?;
    let before = DateTime::from_timestamp(second + HALF_WINDOW_SECONDS, 0)?;
    LogRange::new(from, before).ok()
}

impl TerminalApp {
    pub(super) fn open_saved_health_logs(
        &mut self,
        source: Connection,
        endpoint: String,
        browser: inventory::Browser,
    ) {
        if self.health.connection != Some(source) {
            self.health.select(Some(source), Some(endpoint));
        }
        self.health.log_inspection = self.health.saved.take();
        self.open_health_inventory(browser);
    }

    pub(super) fn return_from_saved_health_logs(&mut self) -> bool {
        let Some(mut state) = self.health.log_inspection.take() else {
            return false;
        };
        match &mut state {
            saved::ViewState::History(resource_history::saved_view::State::Ready {
                visit, ..
            }) => {
                *visit = Arc::new(());
            }
            saved::ViewState::HistoryComparison(state) => state.renew_log_visit(),
            saved::ViewState::ProcessStorageHistory(state) => state.renew_log_visit(),
            _ => {}
        }
        self.health.inventory = None;
        self.health.next_sample = None;
        self.health.saved = Some(state);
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
        let endpoint = ("server.example", "Admin", 2222);
        assert!(same_endpoint(endpoint, ("SERVER.example", "Admin", 2222)));
        assert!(!same_endpoint(endpoint, ("SERVER.example", "admin", 2222)));
        assert!(!same_endpoint(endpoint, ("SERVER.example", "Admin", 22)));
        assert!(!same_endpoint(endpoint, ("other.example", "Admin", 2222)));
    }
}
