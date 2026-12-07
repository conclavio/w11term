use super::{
    ContainerId, DEADLINE, Target,
    compose_configuration::{BATCH_SIZE, MAX_INSPECTED},
    inspect_members_command, valid_compose_project,
};
use crate::ssh::NETWORK;
use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, HashSet},
    time::Duration,
};
use tokio::sync::oneshot;

const FORMAT: &str = include_str!("compose_dependencies.gotmpl");
const TOTAL_DEADLINE: Duration = Duration::from_secs(16);
const MAX_INSPECT_BYTES: usize = 384 * 1024;
const MAX_LABEL_BYTES: usize = 8192;
const MAX_DEPENDENCIES_PER_REPLICA: usize = 64;

#[derive(Debug, Default)]
pub struct ComposeDependencies {
    pub candidates: usize,
    pub inspected: usize,
    pub moved: usize,
    pub without_service: usize,
    pub one_off: usize,
    pub missing_label: usize,
    pub invalid_label: usize,
    pub services: BTreeMap<String, ComposeReplicaSummary>,
    pub relationships: Vec<ComposeDependency>,
}

#[derive(Debug, Default)]
pub struct ComposeReplicaSummary {
    pub total: usize,
    pub running: usize,
    pub healthy: usize,
    pub completed: usize,
    pub needs_attention: usize,
}

#[derive(Debug)]
pub struct ComposeDependency {
    pub source: String,
    pub target: String,
    pub condition: Option<String>,
    pub restart: Option<bool>,
    pub reporting_replicas: usize,
}

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Declaration {
    target: String,
    condition: Option<String>,
    restart: Option<bool>,
}

#[derive(Deserialize)]
struct WireRow {
    id: String,
    project: Option<String>,
    service: Option<String>,
    one_off: Option<String>,
    depends_on: Option<String>,
    state: String,
    health: Option<String>,
    exit_code: Option<i32>,
}

impl Target {
    pub fn compose_dependencies_blocking(
        self,
        project: &str,
        mut cancel: oneshot::Receiver<()>,
    ) -> Result<ComposeDependencies> {
        ensure!(
            valid_compose_project(project),
            "Invalid Compose project name"
        );
        NETWORK.block_on(async {
            tokio::select! {
                biased;
                _ = &mut cancel => bail!("Compose dependency inspection was canceled"),
                result = tokio::time::timeout(TOTAL_DEADLINE, self.compose_dependencies(project)) => {
                    result.context("Compose dependency inspection timed out")?
                }
            }
        })
    }

    async fn compose_dependencies(&self, project: &str) -> Result<ComposeDependencies> {
        let ids = self.compose_member_ids(project).await?;
        let inspected = ids.len().min(MAX_INSPECTED);
        let mut report = ComposeDependencies {
            candidates: ids.len(),
            inspected,
            ..Default::default()
        };
        let mut relationships = BTreeMap::new();
        for expected in ids[..inspected].chunks(BATCH_SIZE) {
            let output = self
                .read_on_connection(
                    "SSH Compose service dependencies",
                    inspect_members_command(expected, FORMAT),
                    DEADLINE,
                    MAX_INSPECT_BYTES,
                    false,
                )
                .await?;
            for row in parse_rows(&output, expected)? {
                report.record(project, row, &mut relationships);
            }
        }
        report.set_relationships(relationships);
        Ok(report)
    }
}

type Relationships = BTreeMap<(String, Declaration), usize>;

impl ComposeDependencies {
    fn record(&mut self, project: &str, row: WireRow, relationships: &mut Relationships) {
        if row.project.as_deref() != Some(project) {
            self.moved += 1;
            return;
        }
        if row
            .one_off
            .is_some_and(|one_off| one_off.eq_ignore_ascii_case("true"))
        {
            self.one_off += 1;
            return;
        }
        let Some(service) = row.service.filter(|name| valid_label_component(name)) else {
            self.without_service += 1;
            return;
        };
        let replicas = self.services.entry(service.clone()).or_default();
        replicas.total += 1;
        let running = row.state == "running";
        let exited = row.state == "exited";
        let healthy = row.health.as_deref() == Some("healthy");
        let unhealthy = row.health.as_deref() == Some("unhealthy");
        replicas.running += usize::from(running);
        replicas.healthy += usize::from(running && healthy);
        replicas.completed += usize::from(exited && row.exit_code == Some(0));
        replicas.needs_attention += usize::from(
            unhealthy
                || matches!(row.state.as_str(), "dead" | "restarting")
                || (exited && row.exit_code.is_some_and(|code| code != 0)),
        );
        let Some(label) = row.depends_on else {
            self.missing_label += 1;
            return;
        };
        let Some(declarations) = parse_label(&label) else {
            self.invalid_label += 1;
            return;
        };
        for declaration in declarations {
            *relationships
                .entry((service.clone(), declaration))
                .or_default() += 1;
        }
    }

    fn set_relationships(&mut self, relationships: Relationships) {
        self.relationships = relationships
            .into_iter()
            .map(|((source, declaration), count)| ComposeDependency {
                source,
                target: declaration.target,
                condition: declaration.condition,
                restart: declaration.restart,
                reporting_replicas: count,
            })
            .collect();
    }
}

fn valid_label_component(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'-'))
}

fn parse_label(label: &str) -> Option<Vec<Declaration>> {
    if label.is_empty() {
        return Some(Vec::new());
    }
    if label.len() > MAX_LABEL_BYTES {
        return None;
    }
    let mut targets = HashSet::new();
    let mut dependencies = Vec::new();
    // Compose writes target:condition:restart. Older releases omitted the
    // condition and restart fields, so unknown values stay unknown here.
    for entry in label.split(',') {
        let mut fields = entry.split(':');
        let target = fields.next()?;
        let condition = fields.next();
        let restart = match fields.next() {
            Some("true") => Some(true),
            Some("false") => Some(false),
            None => None,
            _ => return None,
        };
        if dependencies.len() == MAX_DEPENDENCIES_PER_REPLICA
            || fields.next().is_some()
            || !valid_label_component(target)
            || !targets.insert(target)
            || condition.is_some_and(|value| !valid_label_component(value))
        {
            return None;
        }
        dependencies.push(Declaration {
            target: target.into(),
            condition: condition.map(str::to_owned),
            restart,
        });
    }
    Some(dependencies)
}

fn parse_rows(bytes: &[u8], expected: &[ContainerId]) -> Result<Vec<WireRow>> {
    let output = std::str::from_utf8(bytes).context("Docker dependency records are not UTF-8")?;
    let mut pending: HashSet<_> = expected.iter().map(ContainerId::full).collect();
    let mut records = Vec::new();
    for line in output.lines().filter(|line| !line.trim().is_empty()) {
        let row: WireRow =
            serde_json::from_str(line).context("Invalid Compose dependency record")?;
        ensure!(
            pending.remove(row.id.as_str()),
            "Docker returned an unexpected container ID"
        );
        records.push(row);
    }
    ensure!(
        pending.is_empty(),
        "Docker did not return every inspected container"
    );
    Ok(records)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_legacy_and_current_reported_dependencies() {
        let current = parse_label("cache:service_started:false,db:service_healthy:true").unwrap();
        assert_eq!(current[0].target, "cache");
        assert_eq!(current[0].condition.as_deref(), Some("service_started"));
        assert_eq!(current[0].restart, Some(false));
        assert_eq!(current[1].target, "db");
        assert_eq!(current[1].condition.as_deref(), Some("service_healthy"));
        assert_eq!(current[1].restart, Some(true));
        let legacy = parse_label("cache,db:running_or_healthy").unwrap();
        assert_eq!(legacy[0].condition, None);
        assert_eq!(legacy[0].restart, None);
        assert_eq!(legacy[1].condition.as_deref(), Some("running_or_healthy"));
        assert_eq!(legacy[1].restart, None);
        assert!(parse_label("").unwrap().is_empty());
        for invalid in [
            "cache,cache:service_started:true",
            "cache:service_started:yes",
            "cache:service_started:false:extra",
            "cache,",
            "../cache:service_started:false",
        ] {
            assert!(parse_label(invalid).is_none(), "{invalid}");
        }
        let too_many = (0..=MAX_DEPENDENCIES_PER_REPLICA)
            .map(|index| format!("cache-{index}"))
            .collect::<Vec<_>>()
            .join(",");
        assert!(parse_label(&too_many).is_none());
        assert!(parse_label(&"a".repeat(MAX_LABEL_BYTES + 1)).is_none());
    }

    #[test]
    fn reports_disagreeing_replicas_without_adopting_one_offs_or_another_project() -> Result<()> {
        let specs = [
            (
                "edge",
                Some("web"),
                "False",
                Some("db:service_healthy:false"),
            ),
            (
                "edge",
                Some("web"),
                "False",
                Some("db:service_healthy:false"),
            ),
            (
                "edge",
                Some("web"),
                "false",
                Some("db:service_started:false"),
            ),
            ("edge", Some("web"), "false", Some("unknown,,db")),
            ("edge", Some("db"), "false", Some("")),
            ("edge", Some("db"), "false", None),
            ("edge", Some("db"), "True", Some("web")),
            ("edge-copy", Some("db"), "false", Some("web")),
            ("edge", None, "false", None),
        ];
        let mut rows = Vec::new();
        let mut ids = Vec::new();
        for (index, (project, service, one_off, label)) in specs.into_iter().enumerate() {
            let id = format!("{index:064x}");
            rows.push(
                json!({
                    "id": id, "project": project, "service": service,
                    "one_off": one_off, "depends_on": label,
                    "state": if index == 4 { "running" } else { "exited" },
                    "health": if index == 4 { Some("healthy") } else { None },
                    "exit_code": 0,
                })
                .to_string(),
            );
            ids.push(ContainerId::parse(id)?);
        }
        assert!(parse_rows(rows[0].as_bytes(), &ids).is_err());
        assert!(parse_rows(rows.join("\n").as_bytes(), &ids[1..]).is_err());
        let mut report = ComposeDependencies::default();
        let mut relationships = Relationships::new();
        for row in parse_rows(rows.join("\n").as_bytes(), &ids)? {
            report.record("edge", row, &mut relationships);
        }
        report.set_relationships(relationships);
        assert_eq!(
            (report.moved, report.one_off, report.without_service),
            (1, 1, 1)
        );
        assert_eq!((report.invalid_label, report.missing_label), (1, 1));
        assert_eq!(report.services["web"].total, 4);
        let db = &report.services["db"];
        assert_eq!(
            (db.total, db.running, db.healthy, db.completed),
            (2, 1, 1, 1)
        );
        assert_eq!(report.relationships.len(), 2);
        let healthy = &report.relationships[0];
        assert_eq!((&*healthy.source, &*healthy.target), ("web", "db"));
        assert_eq!(healthy.condition.as_deref(), Some("service_healthy"));
        assert_eq!(healthy.reporting_replicas, 2);
        assert_eq!(report.relationships[1].reporting_replicas, 1);
        let command = inspect_members_command(&ids, FORMAT);
        assert!(command.starts_with("LC_ALL=C docker container inspect --format "));
        assert!(command.ends_with(ids.last().unwrap().full()));
        assert!(command.contains("com.docker.compose.depends_on"));
        assert!(!command.contains(".Config.Env") && !command.contains("json $labels"));
        Ok(())
    }
}
