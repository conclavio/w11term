use super::{ContainerId, DEADLINE, Target, triage};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use std::collections::HashSet;
use tokio::sync::oneshot;

const FORMAT: &str = include_str!("network.gotmpl");
const LIST_FORMAT: &str = include_str!("network_list.gotmpl");
pub(super) const MAX_OUTPUT: usize = 384 * 1024;
const MAX_NETWORKS: usize = 2_048;
const MAX_ENDPOINTS: usize = 1024;
const MAX_SUBNETS: usize = 64;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct DockerNetworkId(String);

impl DockerNetworkId {
    pub(super) fn parse(value: &str) -> Option<Self> {
        let mut bytes = value.bytes();
        (value.len() <= 128
            && bytes
                .next()
                .is_some_and(|byte| byte.is_ascii_alphanumeric())
            && bytes.all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_')))
        .then(|| Self(value.to_owned()))
    }

    pub fn full(&self) -> &str {
        &self.0
    }
}

#[derive(Debug)]
pub struct DockerNetworkRow {
    pub id: DockerNetworkId,
    pub name: String,
    pub driver: String,
    pub scope: String,
    pub compose_project: String,
    pub compose_network: String,
}

#[derive(Deserialize)]
struct NetworkRecord {
    id: String,
    name: String,
    driver: String,
    scope: String,
    compose_project: String,
    #[serde(default)]
    compose_network: String,
}

#[derive(Debug, Deserialize)]
pub struct DockerNetworkDetails {
    id: String,
    pub name: String,
    pub driver: String,
    pub scope: String,
    pub internal: Option<bool>,
    pub attachable: Option<bool>,
    pub ipv4_enabled: Option<bool>,
    pub ipv6_enabled: Option<bool>,
    pub subnets: Vec<Subnet>,
    pub endpoints: Vec<Endpoint>,
}

#[derive(Debug, Deserialize)]
pub struct Subnet {
    pub subnet: Option<String>,
    pub gateway: Option<String>,
    pub range: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct Endpoint {
    pub id: String,
    pub name: Option<String>,
    pub ipv4: Option<String>,
    pub ipv6: Option<String>,
}

impl Endpoint {
    pub fn container_id(&self) -> Option<ContainerId> {
        ContainerId::parse(self.id.clone()).ok()
    }
}

impl Target {
    pub fn docker_networks_blocking(
        self,
        cancel: oneshot::Receiver<()>,
    ) -> Result<Vec<DockerNetworkRow>> {
        let bytes = self.read_blocking(
            "SSH Docker network list",
            list_command(),
            DEADLINE,
            MAX_OUTPUT,
            cancel,
        )?;
        parse_list(&bytes)
    }

    pub fn docker_network_blocking(
        self,
        id: DockerNetworkId,
        cancel: oneshot::Receiver<()>,
    ) -> Result<DockerNetworkDetails> {
        let bytes = self.read_blocking(
            "SSH Docker network details",
            command(&id),
            DEADLINE,
            MAX_OUTPUT,
            cancel,
        )?;
        parse(&id, &bytes)
    }
}

pub(super) fn list_command() -> String {
    let template: String = LIST_FORMAT.lines().map(str::trim).collect();
    format!(
        "LC_ALL=C docker network ls --no-trunc --format {}",
        triage::quote(&template)
    )
}

pub(super) fn parse_list(bytes: &[u8]) -> Result<Vec<DockerNetworkRow>> {
    let text = std::str::from_utf8(bytes).context("Invalid UTF-8 in Docker network list")?;
    let mut rows = Vec::new();
    let mut ids = HashSet::new();
    for line in text.lines().filter(|line| !line.trim().is_empty()) {
        ensure!(
            rows.len() < MAX_NETWORKS,
            "Docker network list exceeds {MAX_NETWORKS} networks"
        );
        let record: NetworkRecord =
            serde_json::from_str(line).context("Invalid Docker network list row")?;
        let id = DockerNetworkId::parse(&record.id).context("Invalid Docker network ID")?;
        ensure!(
            ids.insert(record.id),
            "Docker returned a duplicate network ID"
        );
        rows.push(DockerNetworkRow {
            id,
            name: record.name,
            driver: record.driver,
            scope: record.scope,
            compose_project: record.compose_project,
            compose_network: record.compose_network,
        });
    }
    rows.sort_unstable_by(|left, right| {
        left.name
            .cmp(&right.name)
            .then_with(|| left.id.full().cmp(right.id.full()))
    });
    Ok(rows)
}

fn command(id: &DockerNetworkId) -> String {
    let format: String = FORMAT.lines().map(str::trim).collect();
    format!(
        "LC_ALL=C docker network inspect --format {} -- {}",
        triage::quote(&format),
        id.full()
    )
}

fn parse(id: &DockerNetworkId, bytes: &[u8]) -> Result<DockerNetworkDetails> {
    let mut details: DockerNetworkDetails =
        serde_json::from_slice(bytes).context("Invalid Docker network details")?;
    ensure!(
        details.id == id.full(),
        "Docker no longer reports the selected network ID"
    );
    ensure!(
        details.endpoints.len() <= MAX_ENDPOINTS && details.subnets.len() <= MAX_SUBNETS,
        "Docker network details exceed the supported number of endpoints or subnets"
    );
    let mut ids = HashSet::new();
    ensure!(
        details.endpoints.iter().all(|row| ids.insert(&row.id)),
        "Docker returned a duplicate endpoint ID"
    );
    details.endpoints.sort_unstable_by(|left, right| {
        left.name
            .cmp(&right.name)
            .then_with(|| left.id.cmp(&right.id))
    });
    Ok(details)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn network_inventory_preserves_full_ids_for_duplicate_names() -> Result<()> {
        let id = "a".repeat(64);
        let row = |id: &str, driver: &str| {
            json!({"id": id, "name": "frontend", "driver": driver,
                   "scope": "local", "compose_project": "shop"})
        };
        let bridge = row(&id, "bridge");
        let overlay = row("zz6b8rk2xnyl86a00123asl86", "overlay");
        let rows = parse_list(format!("{overlay}\n{bridge}\n").as_bytes())?;
        assert_eq!(rows[0].id.full(), id);
        assert_eq!(rows[0].compose_project, "shop");
        assert_eq!(rows[1].driver, "overlay");
        assert!(parse_list(format!("{bridge}\n{bridge}\n").as_bytes()).is_err());
        assert!(parse_list(row("--help", "bridge").to_string().as_bytes()).is_err());
        assert!(parse_list(b"").unwrap().is_empty());
        Ok(())
    }

    #[test]
    fn reads_only_the_attached_network_by_exact_id() -> Result<()> {
        for value in ["", "--help", "a'b", "a\nb", "a/b"] {
            assert!(DockerNetworkId::parse(value).is_none());
        }
        let id = DockerNetworkId::parse("abcdef0123456789swarm1234").unwrap();
        let command = command(&id);
        assert!(command.starts_with("LC_ALL=C docker network inspect --format "));
        assert!(command.ends_with(&format!(" -- {}", id.full())));
        assert!(!command.contains('\n'));
        for field in ["Labels", "Options", "EndpointID", "AuxiliaryAddresses"] {
            assert!(!command.contains(field));
        }
        let peer_id = "a".repeat(64);
        let mut output = json!({
            "id": id.full(), "name": "test", "driver": "overlay", "scope": "swarm",
            "internal": true, "ipv6_enabled": true,
            "subnets": [{"subnet": "fd00::/64", "gateway": "fd00::1"}],
            "endpoints": [
                {"id": "lb-test", "name": "test-endpoint"},
                {"id": peer_id, "name": "peer", "ipv6": "fd00::10/64"},
            ],
        });
        let details = parse(&id, &serde_json::to_vec(&output)?)?;
        assert_eq!(details.scope, "swarm");
        assert_eq!(details.ipv4_enabled, None);
        assert_eq!(details.subnets[0].gateway.as_deref(), Some("fd00::1"));
        assert_eq!(details.endpoints[0].container_id().unwrap().full(), peer_id);
        assert!(details.endpoints[1].container_id().is_none());
        output["endpoints"][1]["id"] = json!("lb-test");
        assert!(parse(&id, &serde_json::to_vec(&output)?).is_err());
        output["id"] = json!("another-network");
        let error = parse(&id, &serde_json::to_vec(&output)?).unwrap_err();
        assert!(error.to_string().contains("selected network ID"));
        Ok(())
    }
}
