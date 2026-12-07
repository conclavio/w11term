use super::{
    ContainerId, DEADLINE, DockerNetworkId, DockerNetworkRow, DockerVolumeName, DockerVolumeRow,
    Target,
    compose_configuration::{BATCH_SIZE, MAX_INSPECTED},
    network, triage, valid_compose_project, volume,
};
use crate::ssh::NETWORK;
use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use std::{
    collections::{HashMap, HashSet},
    time::Duration,
};
use tokio::sync::oneshot;

const FORMAT: &str = include_str!("compose_resources.gotmpl");
const INSPECT_BYTES: usize = 512 * 1024;
const DEADLINE_TOTAL: Duration = Duration::from_secs(22);

pub struct ComposeResources {
    pub networks: Vec<(DockerNetworkRow, ComposeResourceUse)>,
    pub volumes: Vec<(DockerVolumeRow, ComposeResourceUse)>,
    pub checked: usize,
    pub candidates: usize,
    pub moved: usize,
    pub unresolved: usize,
}

#[derive(Clone, Copy)]
pub struct ComposeResourceUse {
    pub project_label: bool,
    pub containers: usize,
}

#[derive(Deserialize)]
struct Member {
    id: String,
    project: Option<String>,
    network_ids: Vec<Option<String>>,
    volumes: Vec<Mount>,
}

#[derive(Deserialize)]
struct Mount {
    name: Option<String>,
    driver: Option<String>,
}

#[derive(Default)]
struct Attachments {
    networks: HashMap<DockerNetworkId, usize>,
    volumes: HashMap<(DockerVolumeName, String), usize>,
    moved: usize,
    unresolved: usize,
}

impl Target {
    pub fn compose_resources_blocking(
        self,
        project: &str,
        mut cancel: oneshot::Receiver<()>,
    ) -> Result<ComposeResources> {
        ensure!(
            valid_compose_project(project),
            "Invalid Compose project name"
        );
        NETWORK.block_on(async {
            tokio::select! {
                biased;
                _ = &mut cancel => bail!("Compose resource discovery was canceled"),
                result = tokio::time::timeout(DEADLINE_TOTAL, self.compose_resources(project)) => {
                    result.context("Compose resource discovery timed out")?
                }
            }
        })
    }

    async fn compose_resources(&self, project: &str) -> Result<ComposeResources> {
        let ids = self.compose_member_ids(project).await?;
        let checked = ids.len().min(MAX_INSPECTED);
        let mut attachments = Attachments::default();
        for batch in ids[..checked].chunks(BATCH_SIZE) {
            let bytes = self
                .read_on_connection(
                    "SSH Compose container attachments",
                    inspect_command(batch),
                    DEADLINE,
                    INSPECT_BYTES,
                    false,
                )
                .await?;
            attachments.record(project, batch, &bytes)?;
        }
        let networks = self
            .read_on_connection(
                "SSH Docker network list",
                network::list_command(),
                DEADLINE,
                network::MAX_OUTPUT,
                false,
            )
            .await?;
        let volumes = self
            .read_on_connection(
                "SSH Docker volume list",
                volume::list_command(),
                DEADLINE,
                volume::MAX_OUTPUT,
                false,
            )
            .await?;
        Ok(attachments.combine(
            project,
            checked,
            ids.len(),
            network::parse_list(&networks)?,
            volume::parse_list(&volumes)?,
        ))
    }
}

fn inspect_command(ids: &[ContainerId]) -> String {
    let format: String = FORMAT.lines().map(str::trim).collect();
    let ids = ids
        .iter()
        .map(ContainerId::full)
        .collect::<Vec<_>>()
        .join(" ");
    format!(
        "LC_ALL=C docker container inspect --format {} -- {ids}",
        triage::quote(&format)
    )
}

impl Attachments {
    fn record(&mut self, project: &str, expected: &[ContainerId], bytes: &[u8]) -> Result<()> {
        let text = std::str::from_utf8(bytes).context("Compose attachments are not UTF-8")?;
        let mut pending: HashSet<_> = expected.iter().map(ContainerId::full).collect();
        for line in text.lines().filter(|line| !line.trim().is_empty()) {
            let member: Member =
                serde_json::from_str(line).context("Invalid Compose attachment record")?;
            ensure!(
                pending.remove(member.id.as_str()),
                "Docker returned an unexpected container ID"
            );
            if member.project.as_deref() != Some(project) {
                self.moved += 1;
                continue;
            }
            let networks: HashSet<_> = member
                .network_ids
                .iter()
                .filter_map(|id| {
                    let network = id.as_deref().and_then(DockerNetworkId::parse);
                    self.unresolved += usize::from(network.is_none());
                    network
                })
                .collect();
            let volumes: HashSet<_> = member
                .volumes
                .into_iter()
                .filter_map(|mount| {
                    let volume = mount
                        .name
                        .as_deref()
                        .and_then(DockerVolumeName::parse)
                        .zip(mount.driver.filter(|value| !value.is_empty()));
                    self.unresolved += usize::from(volume.is_none());
                    volume
                })
                .collect();
            for id in networks {
                *self.networks.entry(id).or_default() += 1;
            }
            for volume in volumes {
                *self.volumes.entry(volume).or_default() += 1;
            }
        }
        ensure!(
            pending.is_empty(),
            "Docker did not return every inspected container"
        );
        Ok(())
    }

    fn combine(
        mut self,
        project: &str,
        checked: usize,
        candidates: usize,
        networks: Vec<DockerNetworkRow>,
        volumes: Vec<DockerVolumeRow>,
    ) -> ComposeResources {
        let networks = networks
            .into_iter()
            .filter_map(|row| {
                let uses = self.networks.remove(&row.id).unwrap_or(0);
                project_use(project, &row.compose_project, uses).map(|usage| (row, usage))
            })
            .collect();
        let volumes = volumes
            .into_iter()
            .filter_map(|row| {
                let uses = self
                    .volumes
                    .remove(&(row.name.clone(), row.driver.clone()))
                    .unwrap_or(0);
                project_use(project, &row.compose_project, uses).map(|usage| (row, usage))
            })
            .collect();
        ComposeResources {
            networks,
            volumes,
            checked,
            candidates,
            moved: self.moved,
            unresolved: self.unresolved
                + self.networks.values().sum::<usize>()
                + self.volumes.values().sum::<usize>(),
        }
    }
}

fn project_use(project: &str, label: &str, containers: usize) -> Option<ComposeResourceUse> {
    let project_label = label == project;
    (project_label || containers > 0).then_some(ComposeResourceUse {
        project_label,
        containers,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn combines_exact_project_labels_and_verified_attachments_without_double_counting() -> Result<()>
    {
        let a = "a".repeat(64);
        let b = "b".repeat(64);
        let c = "c".repeat(64);
        let expected = [&a, &b, &c].map(|id| ContainerId::parse(id.clone()).unwrap());
        let first = json!({
            "id": a, "project": "edge", "network_ids": ["attached", "attached", null],
            "volumes": [
                {"name":"data","driver":"local"},
                {"name":"data","driver":"local"},
                {"name":"spare","driver":"old-driver"},
            ],
        });
        let second = json!({"id":b,"project":"edge","network_ids":["attached"],"volumes":[]});
        let moved = json!({"id":c,"project":"edge-other","network_ids":["foreign"],"volumes":[]});
        let mut observed = Attachments::default();
        assert!(
            observed
                .record("edge", &expected, first.to_string().as_bytes())
                .is_err()
        );
        let mut observed = Attachments::default();
        observed.record(
            "edge",
            &expected,
            format!("{moved}\n{first}\n{second}").as_bytes(),
        )?;
        let network_row = |id, project| {
            json!({
                "id": id, "name": id, "driver": "bridge", "scope":"local", "compose_project": project,
            })
        };
        let volume_row = |name, project| {
            json!({
                "name": name, "driver": "local", "scope":"local", "compose_project": project, "compose_volume":"",
            })
        };
        let networks = network::parse_list(
            format!(
                "{}\n{}\n{}",
                network_row("attached", ""),
                network_row("owned", "edge"),
                network_row("foreign", "edge-other"),
            )
            .as_bytes(),
        )?;
        let volumes = volume::parse_list(
            format!("{}\n{}", volume_row("data", ""), volume_row("spare", ""),).as_bytes(),
        )?;
        let resources = observed.combine("edge", expected.len(), 4, networks, volumes);
        assert_eq!(
            (
                resources.checked,
                resources.candidates,
                resources.moved,
                resources.unresolved
            ),
            (3, 4, 1, 2)
        );
        assert_eq!(resources.networks.len(), 2);
        assert_eq!(resources.networks[0].0.name, "attached");
        assert_eq!(resources.networks[0].1.containers, 2);
        assert!(!resources.networks[0].1.project_label);
        assert!(resources.networks[1].1.project_label);
        assert_eq!(resources.networks[1].1.containers, 0);
        assert_eq!(resources.volumes.len(), 1);
        assert_eq!(resources.volumes[0].0.name.as_str(), "data");
        assert_eq!(resources.volumes[0].1.containers, 1);
        let command = inspect_command(&expected);
        for private in [
            "\"Source\"",
            "\"Destination\"",
            "\"IPAddress\"",
            ".Config.Env",
        ] {
            assert!(!command.contains(private));
        }
        Ok(())
    }
}
