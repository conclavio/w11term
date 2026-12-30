mod review;

use super::{
    ContainerId, ContainerRestartPolicy, DEADLINE, DockerImageId, DockerNetworkId,
    DockerVolumeName, Target, inspect_command,
};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use std::collections::BTreeMap;
use tokio::sync::oneshot;

const MAX_OUTPUT: usize = 128 * 1024;
// Docker uses strict field lookups. The template uses index for fields it can omit.
const FORMAT: &str = include_str!("inspect.gotmpl");

#[derive(Debug, Deserialize)]
pub struct ContainerDetails {
    id: String,
    pub name: String,
    pub image: Option<String>,
    pub image_id: Option<String>,
    pub status: String,
    pub exit_code: Option<i64>,
    pub oom_killed: Option<bool>,
    pub health: Option<String>,
    #[serde(default)]
    pub healthcheck_configured: bool,
    pub restarts: Option<u64>,
    pub created: Option<String>,
    pub started: Option<String>,
    pub finished: Option<String>,
    pub memory: Option<u64>,
    nanocpus: Option<u64>,
    cpu_quota: Option<i64>,
    cpu_period: Option<u64>,
    pub cpuset: Option<String>,
    restart_policy: Option<String>,
    restart_max_retries: Option<i64>,
    pub auto_remove: Option<bool>,
    pub logging_driver: Option<String>,
    pub network_mode: Option<String>,
    pub ports: Option<BTreeMap<String, Option<Vec<PortBinding>>>>,
    pub mounts: Vec<Mount>,
    pub networks: Vec<Network>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct PortBinding {
    #[serde(rename = "HostIp")]
    pub host_ip: String,
    pub host_port: String,
}

#[derive(Debug, Deserialize)]
pub struct Mount {
    pub kind: String,
    name: Option<String>,
    pub driver: Option<String>,
    pub source: Option<String>,
    pub destination: String,
    pub read_write: Option<bool>,
}

impl Mount {
    pub fn volume_name(&self) -> Option<DockerVolumeName> {
        if self.kind != "volume" {
            return None;
        }
        DockerVolumeName::parse(self.name.as_deref()?)
    }
}

#[derive(Debug, Deserialize)]
pub struct Network {
    pub name: String,
    pub ipv4: Option<String>,
    pub ipv6: Option<String>,
    network_id: Option<String>,
}

impl Network {
    pub fn id(&self) -> Option<DockerNetworkId> {
        DockerNetworkId::parse(self.network_id.as_deref()?)
    }
}

impl ContainerDetails {
    pub fn pinned_image(&self) -> Option<DockerImageId> {
        DockerImageId::parse(self.image_id.as_deref()?)
    }

    pub fn restart_policy(&self) -> Option<ContainerRestartPolicy> {
        ContainerRestartPolicy::reported(self.restart_policy.as_deref()?, self.restart_max_retries?)
    }

    pub fn restart_policy_name(&self) -> Option<&str> {
        self.restart_policy.as_deref()
    }

    pub fn editable_restart_policy(&self) -> Option<ContainerRestartPolicy> {
        if self.auto_remove != Some(false) {
            return None;
        }
        self.restart_policy()
    }

    pub fn reports_cpu_limit(&self) -> bool {
        self.nanocpus.is_some() || self.cpu_quota.is_some()
    }

    pub fn cpu_limit(&self) -> Option<f64> {
        if let Some(nanocpus) = self.nanocpus.filter(|&limit| limit != 0) {
            return Some(nanocpus as f64 / 1_000_000_000.0);
        }
        let quota = self.cpu_quota.filter(|&quota| quota > 0)?;
        let period = self
            .cpu_period
            .filter(|&period| period != 0)
            .unwrap_or(100_000);
        Some(quota as f64 / period as f64)
    }
}

impl Target {
    pub fn container_details_blocking(
        self,
        id: ContainerId,
        cancel: oneshot::Receiver<()>,
    ) -> Result<ContainerDetails> {
        let bytes = self.read_blocking(
            "SSH Docker container details",
            inspect_command(&id, FORMAT),
            DEADLINE,
            MAX_OUTPUT,
            cancel,
        )?;
        parse(&id, &bytes)
    }
}

fn parse(id: &ContainerId, bytes: &[u8]) -> Result<ContainerDetails> {
    let details: ContainerDetails =
        serde_json::from_slice(bytes).context("Invalid Docker container details")?;
    ensure!(
        details.id == id.full(),
        "Docker no longer reports the selected container ID"
    );
    Ok(details)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn selects_display_fields_for_one_full_id() -> Result<()> {
        let id = ContainerId::parse("a".repeat(64))?;
        let command = inspect_command(&id, FORMAT);
        assert!(!command.contains('\n'));
        assert!(command.starts_with("LC_ALL=C docker container inspect --format "));
        assert!(command.ends_with(&format!(" -- {}", id.full())));
        for field in ["Env", "Labels", "\"Log\"", "\"Output\"", "DriverOpts"] {
            assert!(!command.contains(field));
        }
        Ok(())
    }

    #[test]
    fn enables_edits_only_with_a_known_restart_policy_and_auto_remove_state() -> Result<()> {
        let id = ContainerId::parse("a".repeat(64))?;
        let mut output = json!({
            "id": id.full(), "name": "/web", "status": "running", "mounts": [], "networks": [],
            "restart_policy": "on-failure", "restart_max_retries": 4,
        });
        let details = |output: &serde_json::Value| parse(&id, &serde_json::to_vec(output)?);
        assert_eq!(
            details(&output)?.restart_policy(),
            Some(ContainerRestartPolicy::OnFailure(4))
        );
        assert_eq!(details(&output)?.editable_restart_policy(), None);
        output["auto_remove"] = json!(true);
        assert_eq!(details(&output)?.editable_restart_policy(), None);
        output["auto_remove"] = json!(false);
        assert_eq!(
            details(&output)?.editable_restart_policy(),
            Some(ContainerRestartPolicy::OnFailure(4))
        );
        output["restart_max_retries"] = json!(null);
        assert_eq!(details(&output)?.editable_restart_policy(), None);
        Ok(())
    }

    #[test]
    fn accepts_nullable_ports_and_keeps_the_selected_identity_and_limits() -> Result<()> {
        let id = ContainerId::parse("a".repeat(64))?;
        let mut output = json!({
            "id": id.full(), "name": "/web", "status": "running", "mounts": [], "networks": [],
            "ports": {"80/tcp": null, "443/tcp": [{"HostIp":"::1", "HostPort":"8443"}]},
            "nanocpus": 1500000000u64, "cpu_quota": 250000, "cpu_period": 100000,
        });
        let details = parse(&id, &serde_json::to_vec(&output)?)?;
        assert_eq!(details.cpu_limit(), Some(1.5));
        let ports = details.ports.unwrap();
        assert!(ports["80/tcp"].is_none());
        assert_eq!(ports["443/tcp"].as_ref().unwrap()[0].host_ip, "::1");
        output["nanocpus"] = json!(0);
        output["cpu_period"] = json!(0);
        assert_eq!(
            parse(&id, &serde_json::to_vec(&output)?)?.cpu_limit(),
            Some(2.5)
        );
        output["id"] = json!("b".repeat(64));
        assert!(parse(&id, &serde_json::to_vec(&output)?).is_err());
        Ok(())
    }
}
