use super::{Container, ContainerId, DEADLINE, LIST_FORMAT, Target, triage};
use anyhow::{Context, Result, ensure};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use tokio::sync::oneshot;

const FORMAT: &str = include_str!("volume.gotmpl");
const MAX_OUTPUT: usize = 768 * 1024;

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
            created: None,
        }
    }

    pub fn remember(&mut self, snapshot: &DockerVolumeDetails) {
        self.created = snapshot.created_at();
        self.driver = Some(snapshot.driver.clone());
    }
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
