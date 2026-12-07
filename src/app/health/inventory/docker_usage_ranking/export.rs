use super::*;
use chrono::SecondsFormat;
use serde::Serialize;
use std::io::{self, BufWriter, Write};

#[derive(Serialize)]
struct SnapshotReport {
    kind: &'static str,
    schema_version: u8,
    endpoint: Endpoint,
    sampled_at: String,
    stale: bool,
    scope: Scope,
    sort: Sort,
    reported_containers: usize,
    containers: Vec<Row>,
}

#[derive(Serialize)]
struct Endpoint {
    host: String,
    user: String,
    port: u16,
}

#[derive(Serialize)]
struct Scope {
    compose_project: Option<String>,
    compose_service: Option<String>,
    filter: String,
}

#[derive(Serialize)]
struct Row {
    id: String,
    name: String,
    usage: Option<Reading>,
}

#[derive(Serialize)]
struct Reading {
    cpu_basis_points: Option<u64>,
    memory_used_bytes: Option<u64>,
    memory_limit_basis_points: Option<u64>,
    memory_display: String,
    network_display: String,
    block_io_display: String,
    tasks: Option<u64>,
}

impl From<&ContainerUsage> for Reading {
    fn from(reading: &ContainerUsage) -> Self {
        Self {
            cpu_basis_points: reading.cpu_basis_points(),
            memory_used_bytes: reading.memory_used_bytes(),
            memory_limit_basis_points: reading.memory_basis_points(),
            memory_display: reading.memory.clone(),
            network_display: reading.network.clone(),
            block_io_display: reading.block_io.clone(),
            tasks: reading.pids.parse().ok(),
        }
    }
}

impl Panel {
    fn capture(&self, browser: &Browser, endpoint: Endpoint) -> Option<SnapshotReport> {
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
        Some(SnapshotReport {
            kind: "w11term-docker-usage",
            schema_version: 1,
            endpoint,
            sampled_at: snapshot
                .sampled_at
                .with_timezone(&Local)
                .to_rfc3339_opts(SecondsFormat::Millis, false),
            stale: self.error.is_some(),
            scope: Scope {
                compose_project: browser.compose_project().map(str::to_owned),
                compose_service: browser.compose_service().map(str::to_owned),
                filter: browser.query.clone(),
            },
            sort: Sort::OPTIONS[self.sort].0,
            reported_containers: snapshot.readings.len(),
            containers,
        })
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
            move |file| {
                let mut output = BufWriter::new(file);
                serde_json::to_writer_pretty(&mut output, &capture).map_err(io::Error::other)?;
                output.write_all(b"\n")?;
                output.flush()
            },
            ctx,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn serializes_missing_rows_and_unknown_metrics_without_inventing_zero_usage() {
        let id = "a".repeat(64);
        let missing = Row {
            id: id.clone(),
            name: "unreported".into(),
            usage: None,
        };
        assert_eq!(
            serde_json::to_value(missing).unwrap(),
            json!({ "id": id, "name": "unreported", "usage": null })
        );
        let reading = serde_json::from_value(json!({
            "ID": id, "CPUPerc": "0.00%", "MemUsage": "-- / 128MiB",
            "MemPerc": "--", "NetIO": "--", "BlockIO": "--", "PIDs": "--"
        }))
        .unwrap();
        let encoded = serde_json::to_value(Reading::from(&reading)).unwrap();
        assert_eq!(encoded["cpu_basis_points"], 0);
        assert!(encoded["memory_used_bytes"].is_null());
        assert!(encoded["memory_limit_basis_points"].is_null());
        assert!(encoded["tasks"].is_null());
    }
}
