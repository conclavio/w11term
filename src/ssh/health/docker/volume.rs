use super::{Container, ContainerId, DEADLINE, LIST_FORMAT, Target, triage};
use anyhow::{Context, Result, ensure};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use std::collections::HashSet;
use tokio::sync::oneshot;

const FORMAT: &str = include_str!("volume.gotmpl");
const VOLUME_LIST_FORMAT: &str = include_str!("volume_list.gotmpl");
pub(super) const MAX_OUTPUT: usize = 768 * 1024;
const MAX_VOLUMES: usize = 2_048;

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct DockerVolumeName(String);

impl DockerVolumeName {
    pub(super) fn parse(name: &str) -> Option<Self> {
        let mut bytes = name.bytes();
        (name.len() <= 255
            && bytes
                .next()
                .is_some_and(|first| first.is_ascii_alphanumeric())
            && bytes.all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'-')))
        .then(|| Self(name.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DockerVolumeTarget {
    pub name: DockerVolumeName,
    container: Option<ContainerId>,
    driver: Option<String>,
    scope: Option<String>,
    created: Option<DateTime<Utc>>,
}

impl DockerVolumeTarget {
    pub fn new(
        name: DockerVolumeName,
        container: Option<ContainerId>,
        driver: Option<&str>,
    ) -> Self {
        Self {
            name,
            container,
            driver: driver
                .filter(|driver| !driver.is_empty())
                .map(str::to_owned),
            scope: None,
            created: None,
        }
    }

    pub fn remember(&mut self, snapshot: &DockerVolumeDetails) {
        self.created = snapshot.created_at();
        self.driver = Some(snapshot.driver.clone());
    }
}

#[derive(Debug)]
pub struct DockerVolumeRow {
    pub name: DockerVolumeName,
    pub driver: String,
    pub scope: String,
    pub compose_project: String,
    pub compose_volume: String,
}

impl DockerVolumeRow {
    pub fn target(&self) -> DockerVolumeTarget {
        let mut target = DockerVolumeTarget::new(self.name.clone(), None, Some(&self.driver));
        target.scope = (!self.scope.is_empty()).then(|| self.scope.clone());
        target
    }
}

#[derive(Deserialize)]
struct VolumeRecord {
    name: String,
    driver: String,
    scope: String,
    compose_project: String,
    compose_volume: String,
}

#[derive(Debug, Deserialize)]
pub struct DockerVolumeDetails {
    name: String,
    pub driver: String,
    pub scope: Option<String>,
    pub mountpoint: Option<String>,
    created: Option<String>,
    #[serde(skip)]
    pub containers: Vec<Container>,
}

impl DockerVolumeDetails {
    pub fn created_at(&self) -> Option<DateTime<Utc>> {
        let timestamp = DateTime::parse_from_rfc3339(self.created.as_deref()?).ok()?;
        (timestamp.timestamp() >= 0).then(|| timestamp.to_utc())
    }
}

impl Target {
    pub fn docker_volumes_blocking(
        self,
        cancel: oneshot::Receiver<()>,
    ) -> Result<Vec<DockerVolumeRow>> {
        let bytes = self.read_blocking(
            "SSH Docker volume list",
            list_command(),
            DEADLINE,
            MAX_OUTPUT,
            cancel,
        )?;
        parse_list(&bytes)
    }

    pub fn docker_volume_blocking(
        self,
        target: DockerVolumeTarget,
        cancel: oneshot::Receiver<()>,
    ) -> Result<DockerVolumeDetails> {
        let bytes = self.read_blocking(
            "SSH Docker volume details",
            command(&target.name),
            DEADLINE,
            MAX_OUTPUT,
            cancel,
        )?;
        parse(&target, &bytes)
    }
}

pub(super) fn list_command() -> String {
    let template: String = VOLUME_LIST_FORMAT.lines().map(str::trim).collect();
    format!(
        "LC_ALL=C docker volume ls --format {}",
        triage::quote(&template)
    )
}

pub(super) fn parse_list(bytes: &[u8]) -> Result<Vec<DockerVolumeRow>> {
    let text = std::str::from_utf8(bytes).context("Invalid UTF-8 in Docker volume list")?;
    let mut rows = Vec::new();
    let mut names = HashSet::new();
    for line in text.lines().filter(|line| !line.trim().is_empty()) {
        ensure!(
            rows.len() < MAX_VOLUMES,
            "Docker volume list exceeds {MAX_VOLUMES} volumes"
        );
        let record: VolumeRecord =
            serde_json::from_str(line).context("Invalid Docker volume list row")?;
        let name = DockerVolumeName::parse(&record.name).context("Invalid Docker volume name")?;
        ensure!(
            names.insert(record.name),
            "Docker returned a duplicate volume name"
        );
        rows.push(DockerVolumeRow {
            name,
            driver: record.driver,
            scope: record.scope,
            compose_project: record.compose_project,
            compose_volume: record.compose_volume,
        });
    }
    rows.sort_unstable_by(|left, right| left.name.as_str().cmp(right.name.as_str()));
    Ok(rows)
}

fn command(name: &DockerVolumeName) -> String {
    let details: String = FORMAT.lines().map(str::trim).collect();
    let containers: String = LIST_FORMAT.lines().map(str::trim).collect();
    format!(
        "LC_ALL=C docker volume inspect --format {} -- {} || exit $?\n\
         exec env LC_ALL=C docker container ls --all --no-trunc --filter {} --format {}",
        triage::quote(&details),
        name.as_str(),
        triage::quote(&format!("volume={}", name.as_str())),
        triage::quote(&containers),
    )
}

fn parse(target: &DockerVolumeTarget, bytes: &[u8]) -> Result<DockerVolumeDetails> {
    let mut parts = bytes.splitn(2, |&byte| byte == b'\n');
    let header = parts
        .next()
        .context("Docker did not report volume details")?;
    let members = parts
        .next()
        .context("Docker did not finish the volume details record")?;
    let mut snapshot: DockerVolumeDetails =
        serde_json::from_slice(header).context("Invalid Docker volume details")?;
    ensure!(
        snapshot.name == target.name.as_str()
            && !snapshot.driver.is_empty()
            && target
                .driver
                .as_ref()
                .is_none_or(|driver| driver == &snapshot.driver)
            && target
                .scope
                .as_ref()
                .is_none_or(|scope| snapshot.scope.as_ref() == Some(scope))
            && target
                .created
                .is_none_or(|created| snapshot.created_at() == Some(created)),
        "Docker no longer reports the selected volume identity"
    );
    snapshot.containers = super::parse(members).context("Invalid Docker volume consumer list")?;
    ensure!(
        target
            .container
            .as_ref()
            .is_none_or(|container| { snapshot.containers.iter().any(|row| &row.id == container) }),
        "Docker no longer reports this volume on the selected container"
    );
    Ok(snapshot)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn catalog_volume_target_checks_driver_and_scope_without_requiring_a_consumer() -> Result<()> {
        let row = |name| {
            json!({
                "name": name, "driver": "example-driver", "scope": "global",
                "compose_project": "fixture", "compose_volume": "store",
            })
        };
        let record = row("fixture_store");
        let rows = parse_list(format!("{record}\n{}\n", row("archive")).as_bytes())?;
        assert_eq!(rows[0].name.as_str(), "archive");
        assert_eq!(rows[1].compose_volume, "store");
        assert_eq!(rows[1].compose_project, "fixture");
        let target = rows[1].target();
        let mut header =
            json!({"name": "fixture_store", "driver": "example-driver", "scope": "global"});
        assert!(
            parse(&target, format!("{header}\n").as_bytes())?
                .containers
                .is_empty()
        );
        header["scope"] = json!("local");
        assert!(parse(&target, format!("{header}\n").as_bytes()).is_err());
        assert!(parse_list(format!("{record}\n{record}").as_bytes()).is_err());
        assert!(parse_list(row("--help").to_string().as_bytes()).is_err());
        Ok(())
    }

    #[test]
    fn verifies_the_volume_and_counts_stopped_containers() -> Result<()> {
        for name in ["", "..", "--flag", "a'\nb", "/tmp/data", "vol=other"] {
            assert!(DockerVolumeName::parse(name).is_none());
        }
        let name = DockerVolumeName::parse("prod_data.1").unwrap();
        let source = ContainerId::parse("a".repeat(64))?;
        let mut target = DockerVolumeTarget::new(name.clone(), Some(source.clone()), Some("local"));
        let remote = command(&target.name);
        assert!(remote.contains(" -- prod_data.1 || exit $?"));
        assert!(remote.contains("--all --no-trunc --filter 'volume=prod_data.1'"));
        for private in ["\"Options\"", ".Labels", ".Env"] {
            assert!(!remote.contains(private));
        }
        let mut header = json!({
            "name": "prod_data.1", "driver": "local", "scope": "local",
            "mountpoint": "/var/lib/docker/volumes/prod_data.1/_data",
            "created": "2026-01-01T00:05:00Z",
        });
        let consumers = json!({
            "ID": source.full(), "Names": "worker",
            "Image": "busybox", "State": "exited", "Status": "Exited (0)",
        });
        let document = |header: &serde_json::Value| format!("{header}\n{consumers}\n");
        let snapshot = parse(&target, document(&header).as_bytes())?;
        assert_eq!(snapshot.containers[0].state, "exited");
        target.remember(&snapshot);
        header["created"] = json!("2026-01-01T01:05:00+01:00");
        assert!(parse(&target, document(&header).as_bytes()).is_ok());
        assert!(parse(&target, format!("{header}\n").as_bytes()).is_err());
        header["created"] = json!("2026-01-02T00:05:00Z");
        let error = parse(&target, document(&header).as_bytes()).unwrap_err();
        assert!(error.to_string().contains("selected volume identity"));

        let mut listed = DockerVolumeTarget::new(name, None, Some("local"));
        let empty = parse(&listed, format!("{header}\n").as_bytes())?;
        assert!(empty.containers.is_empty());
        listed.remember(&empty);
        assert_eq!(
            parse(&listed, document(&header).as_bytes())?
                .containers
                .len(),
            1
        );
        header["driver"] = json!("other");
        assert!(parse(&listed, document(&header).as_bytes()).is_err());
        Ok(())
    }
}
