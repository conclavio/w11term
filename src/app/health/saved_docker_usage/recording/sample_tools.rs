use super::*;
use w11term::ssh::health::ContainerId;

pub struct Request {
    source: Connection,
    offset: u64,
    id: String,
    tool: Tool,
}

#[derive(Clone, Copy)]
enum Tool {
    Logs,
    Events,
}

impl Browser {
    pub(super) fn sample_connection(&self, app: &TerminalApp) -> Option<Connection> {
        let endpoint = self.recording.endpoint();
        app.saved_log_connection((&endpoint.host, &endpoint.user, endpoint.port))
    }

    pub(super) fn sample_tool_buttons(
        &self,
        row: &Row,
        offset: u64,
        source: Connection,
        enabled: bool,
        ctx: &ViewContext<TerminalApp>,
    ) -> [View; 2] {
        let visit = self.visit.clone();
        let name = diagnostics::safe_text(&row.name);
        [Tool::Logs, Tool::Events].map(|tool| {
            let (label, glyph) = match tool {
                Tool::Logs => ("Logs around sample", "\u{e8a5}"),
                Tool::Events => ("Events around sample", "\u{e81c}"),
            };
            let visit = visit.clone();
            let id = row.id.clone();
            saved::comparison_button(
                &format!("{label} for {name}"),
                glyph,
                enabled,
                ctx.callback(move |_| {
                    message(Action::OpenSampleTool(
                        visit.clone(),
                        Request {
                            source,
                            offset,
                            id: id.clone(),
                            tool,
                        },
                    ))
                }),
            )
        })
    }

    pub(in crate::app::health::saved_docker_usage) fn return_from_sample_tool(
        &mut self,
    ) -> Option<inventory::Browser> {
        self.visit = Arc::new(());
        let mut inventory = *self.sample_return_inventory.take()?;
        if inventory.pending() {
            // A request completed while the recording owned the drawer cannot update this browser.
            inventory.reset(None);
        }
        Some(inventory)
    }

    fn sample_tool_browser(&self, request: &Request) -> Option<inventory::Browser> {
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
        let event = inventory::LogEvent::new(time)?;
        let name = row.name.clone();
        let back = "Back to Docker recording";
        Some(match request.tool {
            Tool::Logs => inventory::Browser::historical_container_log(id, name, event, back),
            Tool::Events => {
                inventory::Browser::historical_container_events(id, name, event.range, back)
            }
        })
    }
}

impl TerminalApp {
    pub(super) fn open_docker_recording_sample_tool(&mut self, visit: &Arc<()>, request: Request) {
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
            || browser.sample_connection(self) != Some(request.source)
        {
            return;
        }
        let Some(inventory) = browser.sample_tool_browser(&request) else {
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
            browser.sample_return_inventory = prior_inventory.map(Box::new);
        }
        self.open_saved_health_logs(request.source, endpoint, inventory);
        self.health.pinned_saved_log = Some(request.source);
    }
}
