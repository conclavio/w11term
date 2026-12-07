use super::*;
use w11term::ssh::health::ContainerId;

pub struct Request {
    source: Connection,
    offset: u64,
    id: String,
}

impl Browser {
    pub(super) fn log_connection(&self, app: &TerminalApp) -> Option<Connection> {
        let endpoint = self.recording.endpoint();
        app.saved_log_connection((&endpoint.host, &endpoint.user, endpoint.port))
    }

    pub(super) fn log_button(
        &self,
        row: &Row,
        offset: u64,
        source: Connection,
        enabled: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> View {
        let visit = self.visit.clone();
        let id = row.id.clone();
        saved::comparison_button(
            &format!(
                "Logs around sample for {}",
                diagnostics::safe_text(&row.name)
            ),
            "\u{e8a5}",
            enabled,
            ctx.callback(move |_| {
                message(Action::OpenLogs(
                    visit.clone(),
                    Request {
                        source,
                        offset,
                        id: id.clone(),
                    },
                ))
            }),
        )
    }

    pub(in crate::app::health::saved_docker_usage) fn return_from_logs(
        &mut self,
    ) -> Option<inventory::Browser> {
        self.visit = Arc::new(());
        let mut inventory = *self.log_return_inventory.take()?;
        if inventory.pending() {
            // A request completed while the recording owned the drawer cannot update this browser.
            inventory.reset();
        }
        Some(inventory)
    }

    fn log_browser(&self, request: &Request) -> Option<inventory::Browser> {
        let slot = self.recording.slots().get(self.selected)?;
        if self.show_peaks || slot.offset_seconds != request.offset {
            return None;
        }
        let RecordingSample::Captured {
            sampled_at,
            containers,
        } = &slot.sample
        else {
            return None;
        };
        let row = containers.iter().find(|row| row.id == request.id)?;
        let id = ContainerId::parse(row.id.clone()).ok()?;
        let time = DateTime::parse_from_rfc3339(sampled_at).ok()?;
        Some(inventory::Browser::historical_container_log(
            id,
            row.name.clone(),
            saved_logs::range_around(time)?,
            "Back to Docker recording",
        ))
    }
}

impl TerminalApp {
    pub(super) fn open_docker_recording_logs(&mut self, visit: &Arc<()>, request: Request) {
        if !self.health.open || self.export.pending.is_some() {
            return;
        }
        let Some(saved::ViewState::DockerUsage(super::super::State::Recording(State::Ready(
            browser,
        )))) = &self.health.saved
        else {
            return;
        };
        if !Arc::ptr_eq(visit, &browser.visit)
            || browser.log_connection(self) != Some(request.source)
        {
            return;
        }
        let Some(logs) = browser.log_browser(&request) else {
            return;
        };
        let endpoint = browser.recording.endpoint();
        let endpoint = diagnostics::ssh_endpoint(&endpoint.user, &endpoint.host, endpoint.port);
        let prior_inventory = (self.health.connection == Some(request.source))
            .then(|| self.health.inventory.take())
            .flatten();
        if let Some(saved::ViewState::DockerUsage(super::super::State::Recording(State::Ready(
            browser,
        )))) = &mut self.health.saved
        {
            browser.log_return_inventory = prior_inventory.map(Box::new);
        }
        self.open_saved_health_logs(request.source, endpoint, logs);
        self.health.pinned_saved_log = Some(request.source);
    }
}
