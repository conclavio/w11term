use super::{ContainerId, DEADLINE, MAX_CONTAINERS, Target, triage, valid_compose_project};
use crate::ssh::NETWORK;
use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, HashSet},
    time::Duration,
};
use tokio::sync::oneshot;

const FORMAT: &str = include_str!("compose_configuration.gotmpl");
const DEADLINE_TOTAL: Duration = Duration::from_secs(16);
const LIST_BYTES: usize = MAX_CONTAINERS * 68;
const INSPECT_BYTES: usize = 512 * 1024;
pub(super) const MAX_INSPECTED: usize = 256;
pub(super) const BATCH_SIZE: usize = 32;

#[derive(Debug)]
pub struct ComposeConfiguration {
    pub inspected: usize,
    pub candidates: usize,
    pub unavailable: usize,
    pub moved: usize,
    pub sources: Vec<ComposeConfigurationSource>,
}

#[derive(Debug)]
pub struct ComposeConfigurationSource {
    pub directory: Option<String>,
    pub files: Option<String>,
    pub containers: Vec<String>,
}

#[derive(Deserialize)]
struct WireRow {
    id: String,
    name: String,
    project: Option<String>,
    directory: Option<String>,
    files: Option<String>,
}

type Sources = BTreeMap<(Option<String>, Option<String>), Vec<String>>;

impl Target {
    pub fn compose_configuration_blocking(
        self,
        project: &str,
        mut cancel: oneshot::Receiver<()>,
    ) -> Result<ComposeConfiguration> {
        ensure!(
            valid_compose_project(project),
            "Invalid Compose project name"
        );
        NETWORK.block_on(async {
            tokio::select! {
                biased;
                _ = &mut cancel => bail!("Compose configuration inspection was canceled"),
                result = tokio::time::timeout(DEADLINE_TOTAL, self.compose_configuration(project)) => {
                    result.context("Compose configuration inspection timed out")?
                }
            }
        })
    }

    pub(super) async fn compose_member_ids(&self, project: &str) -> Result<Vec<ContainerId>> {
        let listing = self
            .read_on_connection(
                "SSH Compose project members",
                list_command(project),
                DEADLINE,
                LIST_BYTES,
                false,
            )
            .await?;
        parse_ids(&listing)
    }

    async fn compose_configuration(&self, project: &str) -> Result<ComposeConfiguration> {
        let mut ids = self.compose_member_ids(project).await?;
        let candidates = ids.len();
        ids.truncate(MAX_INSPECTED);
        let mut source_groups = Sources::new();
        let mut unavailable = 0;
        let mut moved = 0;
        for expected in ids.chunks(BATCH_SIZE) {
            let output = self
                .read_on_connection(
                    "SSH Compose project configuration labels",
                    inspect_command(expected),
                    DEADLINE,
                    INSPECT_BYTES,
                    false,
                )
                .await?;
            for record in parse_rows(&output, expected)? {
                if record.project.as_deref() != Some(project) {
                    moved += 1;
                    continue;
                }
                let directory = record.directory.filter(|value| !value.is_empty());
                let files = record.files.filter(|value| !value.is_empty());
                if directory.is_none() && files.is_none() {
                    unavailable += 1;
                    continue;
                }
                let name = record.name.trim_start_matches('/');
                let name = if name.is_empty() {
                    &record.id[..12]
                } else {
                    name
                };
                source_groups
                    .entry((directory, files))
                    .or_default()
                    .push(name.to_owned());
            }
        }
        let mut sources: Vec<_> = source_groups
            .into_iter()
            .map(|((directory, files), mut containers)| {
                containers.sort_unstable();
                ComposeConfigurationSource {
                    directory,
                    files,
                    containers,
                }
            })
            .collect();
        sources.sort_by_key(|source| std::cmp::Reverse(source.containers.len()));
        Ok(ComposeConfiguration {
            inspected: ids.len(),
            candidates,
            unavailable,
            moved,
            sources,
        })
    }
}

fn list_command(project: &str) -> String {
    let filter = format!("label=com.docker.compose.project={project}");
    format!(
        "LC_ALL=C docker container ls --all --no-trunc --filter {} --format '{{{{.ID}}}}'",
        triage::quote(&filter)
    )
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

fn parse_ids(bytes: &[u8]) -> Result<Vec<ContainerId>> {
    let output = std::str::from_utf8(bytes).context("Docker container IDs are not UTF-8")?;
    let mut ids = HashSet::new();
    for value in output.lines().filter(|line| !line.trim().is_empty()) {
        ensure!(
            ids.len() < MAX_CONTAINERS,
            "Too many containers in this Compose project"
        );
        let id = ContainerId::parse(value.to_owned())?;
        ensure!(ids.insert(id), "Duplicate Docker container ID");
    }
    let mut ids: Vec<_> = ids.into_iter().collect();
    ids.sort_unstable_by(|left, right| left.full().cmp(right.full()));
    Ok(ids)
}

fn parse_rows(bytes: &[u8], expected: &[ContainerId]) -> Result<Vec<WireRow>> {
    let output = std::str::from_utf8(bytes).context("Compose project labels are not UTF-8")?;
    let mut pending: HashSet<_> = expected.iter().map(ContainerId::full).collect();
    let mut records = Vec::new();
    for line in output.lines().filter(|line| !line.trim().is_empty()) {
        let record: WireRow =
            serde_json::from_str(line).context("Invalid Compose configuration label record")?;
        ensure!(
            pending.remove(record.id.as_str()),
            "Docker returned an unexpected container ID"
        );
        ensure!(
            record.name.len() <= 1024
                && record
                    .directory
                    .as_ref()
                    .is_none_or(|path| path.len() <= 4096)
                && record
                    .files
                    .as_ref()
                    .is_none_or(|paths| paths.len() <= 32 * 1024),
            "Compose configuration label record is too large"
        );
        records.push(record);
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
    fn accepts_only_full_expected_ids_and_projects_only_source_labels() -> Result<()> {
        let a = "a".repeat(64);
        let b = "b".repeat(64);
        let ids = parse_ids(format!("{b}\n{a}\n").as_bytes())?;
        assert_eq!(ids[0].full(), a);
        assert!(parse_ids(format!("{a}\n{a}\n").as_bytes()).is_err());
        assert!(parse_ids(b"short\n").is_err());
        let command = inspect_command(&ids);
        assert!(command.ends_with(&format!(" -- {a} {b}")));
        assert!(!command.contains("json .Config") && !command.contains("environment_file"));
        let first = json!({"id":a,"name":"/web","project":"edge","directory":"/srv/site files","files":"/srv/site files/compose.yaml,/srv/site files/local.yaml"});
        let second =
            json!({"id":b,"name":"/worker","project":"other","directory":null,"files":null});
        let records = parse_rows(format!("{second}\n{first}\n").as_bytes(), &ids)?;
        assert_eq!(
            records[1].files.as_deref(),
            Some("/srv/site files/compose.yaml,/srv/site files/local.yaml")
        );
        assert!(parse_rows(format!("{first}\n{first}\n").as_bytes(), &ids).is_err());
        assert!(parse_rows(format!("{first}\n").as_bytes(), &ids).is_err());
        Ok(())
    }
}
