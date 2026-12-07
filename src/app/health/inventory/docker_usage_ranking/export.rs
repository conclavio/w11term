use super::*;
use w11term::ssh::health::saved::docker_usage::{Endpoint, Reading, Report, Row, Scope};

impl Panel {
    fn capture(&self, browser: &Browser, endpoint: Endpoint) -> Option<Report> {
        let snapshot = self.snapshot.as_ref()?;
        let containers = self
            .ranked_rows(snapshot)
            .into_iter()
            .map(|(id, name)| Row {
                id: id.full().to_owned(),
                name: name.clone(),
                usage: snapshot.readings.get(id).map(Reading::from),
            })
            .collect();
        Some(Report::new(
            endpoint,
            snapshot.sampled_at.with_timezone(&Local).fixed_offset(),
            self.error.is_some(),
            Scope {
                compose_project: browser.compose_project().map(str::to_owned),
                compose_service: browser.compose_service().map(str::to_owned),
                filter: browser.query.clone(),
            },
            Sort::OPTIONS[self.sort].0,
            containers,
        ))
    }
}

impl TerminalApp {
    pub(in crate::app::health::inventory) fn save_docker_usage_snapshot(
        &mut self,
        visit: &Arc<()>,
        ctx: &ComponentContext<Self>,
    ) {
        if self.export.pending.is_some() {
            return;
        }
        let Some(source) = self.health.connection else {
            return;
        };
        let Some(link) = self
            .health_log_session()
            .filter(|session| session.pane_id == source.pane)
            .and_then(|session| session.ssh_connection_at(source.generation))
        else {
            return;
        };
        let (host, user, port, _) = link.verified_endpoint();
        let endpoint = Endpoint {
            host: host.to_owned(),
            user: user.to_owned(),
            port,
        };
        let Some(capture) = self
            .health
            .inventory
            .as_ref()
            .filter(|browser| Arc::ptr_eq(&browser.visit, visit) && browser.inspection.is_none())
            .and_then(|browser| {
                browser
                    .docker_usage_ranking
                    .as_ref()?
                    .capture(browser, endpoint)
            })
        else {
            return;
        };
        self.begin_text_export(
            text_export::Subject::DockerUsageSnapshot,
            move |file| capture.write(file),
            ctx,
        );
    }
}
