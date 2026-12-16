use super::*;
use w11term::{events::CommandLink, ssh::health::LogRange};

#[derive(Clone, Copy)]
pub(super) struct Context {
    history: TabId,
    link: CommandLink,
    pub(super) source: Connection,
}

impl TerminalApp {
    pub(in crate::app) fn history_log_session(
        &self,
        pane: u64,
        generation: u64,
    ) -> Option<&Session> {
        let Page::Terminal(live) = &self.tabs.get(self.tab_for_pane(pane)?)?.page else {
            return None;
        };
        (live.session.health_connection_generation() == Some(generation)).then_some(&live.session)
    }

    fn command_log_session(&self, logs: Context) -> Option<&Session> {
        if self.tabs.active_id() != Some(logs.history) {
            return None;
        }
        let Page::CommandHistory(page) = &self.tabs.active()?.page else {
            return None;
        };
        if !page.shows_command(logs.source.pane, logs.link) {
            return None;
        }
        self.history_log_session(logs.source.pane, logs.source.generation)
    }

    pub(super) fn health_log_session(&self) -> Option<&Session> {
        let Some(logs) = self.health.command_logs else {
            return match self.health.pinned_saved_log {
                Some(source) => self.history_log_session(source.pane, source.generation),
                None => self.triage_session(),
            };
        };
        let session = self.command_log_session(logs)?;
        session
            .frames
            .load()
            .has_command(logs.link)
            .then_some(session)
    }

    pub(in crate::app) fn open_command_history_logs(
        &mut self,
        history: TabId,
        pane: u64,
        link: CommandLink,
        destination: LogDestination,
        ctx: &ComponentContext<Self>,
    ) {
        let source = Connection {
            pane,
            generation: link.generation,
        };
        let logs = Context {
            history,
            link,
            source,
        };
        let Some(session) = self.command_log_session(logs) else {
            return;
        };
        let frame = session.frames.load();
        let Some(range) = frame
            .command_for_link(link)
            .and_then(|entry| LogRange::cover_command(entry.timing).ok())
        else {
            return;
        };
        let Some(connection) = session.ssh_connection_at(source.generation) else {
            return;
        };
        let (host, user, port, _) = connection.verified_endpoint();
        let endpoint = diagnostics::ssh_endpoint(user, host, port);
        self.start_live_health(ctx);
        self.health.command_logs = Some(logs);
        self.health.select(Some(source), Some(endpoint));
        let browser = destination.interval_browser(range, "Back to command history", None);
        self.open_health_inventory(browser);
    }
}
