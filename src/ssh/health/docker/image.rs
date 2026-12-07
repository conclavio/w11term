use super::{Container, ContainerId, DEADLINE, LIST_FORMAT, Target, triage};
use crate::ssh::NETWORK;
use anyhow::{Context, Result, bail, ensure};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    time::Duration,
};
use tokio::sync::oneshot;

const FORMAT: &str = include_str!("image.gotmpl");
const IMAGE_LIST_FORMAT: &str = include_str!("image_list.gotmpl");
const IDENTITY_FORMAT: &str = r#"{"id":{{json .Id}},"image":{{json (index . "Image")}}}"#;
const DETAIL_BYTES: usize = 128 * 1024;
const LIST_BYTES: usize = 768 * 1024;
const IDENTITY_BYTES: usize = 32 * 1024;
const MAX_CANDIDATES: usize = 256;
const MAX_IMAGE_RECORDS: usize = 4_096;
const BATCH_SIZE: usize = 64;
const CONSUMER_DEADLINE: Duration = Duration::from_secs(14);

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct DockerImageId(String);

impl DockerImageId {
    pub(super) fn parse(value: &str) -> Option<Self> {
        let digest = value.strip_prefix("sha256:")?;
        (digest.len() == 64
            && digest
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase()))
        .then(|| Self(value.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Debug)]
pub struct DockerImageRow {
    pub id: DockerImageId,
    pub tags: BTreeSet<String>,
    pub digests: BTreeSet<String>,
}

impl DockerImageRow {
    pub fn references(&self) -> impl Iterator<Item = &str> {
        self.tags.iter().chain(&self.digests).map(String::as_str)
    }
}

#[derive(Deserialize)]
struct ImageRecord {
    id: String,
    repository: String,
    tag: String,
    digest: String,
}

#[derive(Debug, Deserialize)]
pub struct DockerImageDetails {
    id: String,
    pub tags: Option<Vec<String>>,
    pub digests: Option<Vec<String>>,
    pub os: Option<String>,
    pub architecture: Option<String>,
    pub variant: Option<String>,
    size: Option<i64>,
    created: Option<String>,
    pub layers: Option<Vec<String>>,
}

impl DockerImageDetails {
    pub fn created_at(&self) -> Option<DateTime<Utc>> {
        let timestamp = DateTime::parse_from_rfc3339(self.created.as_deref()?).ok()?;
        (timestamp.timestamp() >= 0).then(|| timestamp.to_utc())
    }

    pub fn size_bytes(&self) -> Option<u64> {
        u64::try_from(self.size?).ok()
    }
}

pub struct DockerImageConsumers {
    pub rows: Vec<Container>,
    pub checked: usize,
    pub candidates: usize,
}

impl Target {
    pub fn docker_images_blocking(
        self,
        cancel: oneshot::Receiver<()>,
    ) -> Result<Vec<DockerImageRow>> {
        let template: String = IMAGE_LIST_FORMAT.lines().map(str::trim).collect();
        let command = format!(
            "LC_ALL=C docker image ls --no-trunc --digests --format {}",
            triage::quote(&template),
        );
        let bytes = self.read_blocking(
            "SSH Docker image list",
            command,
            DEADLINE,
            LIST_BYTES,
            cancel,
        )?;
        parse_image_list(&bytes)
    }

    pub fn docker_image_blocking(
        self,
        id: DockerImageId,
        cancel: oneshot::Receiver<()>,
    ) -> Result<DockerImageDetails> {
        let bytes = self.read_blocking(
            "SSH Docker image details",
            image_command(&id),
            DEADLINE,
            DETAIL_BYTES,
            cancel,
        )?;
        parse_image(&id, &bytes)
    }

    pub fn docker_image_consumers_blocking(
        self,
        id: DockerImageId,
        mut cancel: oneshot::Receiver<()>,
    ) -> Result<DockerImageConsumers> {
        NETWORK.block_on(async {
            tokio::select! {
                biased;
                _ = &mut cancel => bail!("Docker image container verification was canceled"),
                result = tokio::time::timeout(CONSUMER_DEADLINE, self.image_consumers(&id)) => {
                    result.context("Docker image container verification timed out")?
                }
            }
        })
    }

    async fn image_consumers(&self, image: &DockerImageId) -> Result<DockerImageConsumers> {
        let listing = self
            .read_on_connection(
                "SSH Docker image candidates",
                consumers_command(image),
                DEADLINE,
                LIST_BYTES,
                false,
            )
            .await?;
        let mut candidates = super::parse(&listing)?;
        let total = candidates.len();
        candidates.truncate(MAX_CANDIDATES);
        let checked = candidates.len();
        let mut matching = HashSet::new();
        for batch in candidates.chunks(BATCH_SIZE) {
            let checked_rows = self
                .read_on_connection(
                    "SSH Docker container image IDs",
                    identity_command(batch),
                    DEADLINE,
                    IDENTITY_BYTES,
                    false,
                )
                .await?;
            matching.extend(parse_identities(image, batch, &checked_rows)?);
        }
        candidates.retain(|row| matching.contains(&row.id));
        Ok(DockerImageConsumers {
            rows: candidates,
            checked,
            candidates: total,
        })
    }
}

fn parse_image_list(bytes: &[u8]) -> Result<Vec<DockerImageRow>> {
    let text = std::str::from_utf8(bytes).context("Invalid UTF-8 in Docker image list")?;
    let mut images = HashMap::new();
    let present = |value: &str| !value.is_empty() && value != "<none>";
    for (index, line) in text
        .lines()
        .filter(|line| !line.trim().is_empty())
        .enumerate()
    {
        ensure!(
            index < MAX_IMAGE_RECORDS,
            "Docker image list exceeds {MAX_IMAGE_RECORDS} rows"
        );
        let record: ImageRecord =
            serde_json::from_str(line).context("Invalid Docker image list row")?;
        let id =
            DockerImageId::parse(&record.id).context("Docker did not report a full image ID")?;
        let row = images.entry(id.clone()).or_insert_with(|| DockerImageRow {
            id,
            tags: BTreeSet::new(),
            digests: BTreeSet::new(),
        });
        let named = present(&record.repository);
        if named && present(&record.tag) {
            row.tags
                .insert(format!("{}:{}", record.repository, record.tag));
        }
        if present(&record.digest) {
            row.digests.insert(if named {
                format!("{}@{}", record.repository, record.digest)
            } else {
                record.digest
            });
        }
    }
    let mut rows = images.into_values().collect::<Vec<_>>();
    rows.sort_unstable_by(|left, right| {
        let left_ref = left.references().next();
        let right_ref = right.references().next();
        left.tags
            .is_empty()
            .cmp(&right.tags.is_empty())
            .then_with(|| left_ref.is_none().cmp(&right_ref.is_none()))
            .then_with(|| left_ref.cmp(&right_ref))
            .then_with(|| left.id.as_str().cmp(right.id.as_str()))
    });
    Ok(rows)
}

fn image_command(image: &DockerImageId) -> String {
    let format: String = FORMAT.lines().map(str::trim).collect();
    format!(
        "LC_ALL=C docker image inspect --format {} -- {}",
        triage::quote(&format),
        image.as_str(),
    )
}

fn consumers_command(image: &DockerImageId) -> String {
    let format: String = LIST_FORMAT.lines().map(str::trim).collect();
    format!(
        "LC_ALL=C docker container ls --all --no-trunc --filter {} --format {}",
        triage::quote(&format!("ancestor={}", image.as_str())),
        triage::quote(&format),
    )
}

fn identity_command(batch: &[Container]) -> String {
    let ids: Vec<_> = batch.iter().map(|row| row.id.full()).collect();
    format!(
        "LC_ALL=C docker container inspect --format {} -- {}",
        triage::quote(IDENTITY_FORMAT),
        ids.join(" "),
    )
}

fn parse_image(id: &DockerImageId, bytes: &[u8]) -> Result<DockerImageDetails> {
    let details: DockerImageDetails =
        serde_json::from_slice(bytes).context("Invalid Docker image details")?;
    ensure!(
        details.id == id.as_str(),
        "Docker no longer reports the selected image ID"
    );
    Ok(details)
}

#[derive(Deserialize)]
struct Identity {
    id: String,
    image: String,
}

fn parse_identities(
    image: &DockerImageId,
    batch: &[Container],
    bytes: &[u8],
) -> Result<Vec<ContainerId>> {
    let mut expected: HashSet<_> = batch.iter().map(|row| row.id.full()).collect();
    let mut matches = Vec::new();
    for line in std::str::from_utf8(bytes)?
        .lines()
        .filter(|line| !line.trim().is_empty())
    {
        let identity: Identity =
            serde_json::from_str(line).context("Invalid Docker container image ID record")?;
        ensure!(
            expected.remove(identity.id.as_str()),
            "Docker returned an unexpected container ID"
        );
        if identity.image == image.as_str() {
            matches.push(ContainerId::parse(identity.id)?);
        }
    }
    ensure!(
        expected.is_empty(),
        "Docker did not return every requested container ID"
    );
    Ok(matches)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn verifies_the_pinned_image_and_excludes_descendants_from_consumers() -> Result<()> {
        let image = format!("sha256:{}", "a".repeat(64));
        let descendant = format!("sha256:{}", "b".repeat(64));
        let id = DockerImageId::parse(&image).unwrap();
        assert!(DockerImageId::parse("repo:latest").is_none());
        assert!(DockerImageId::parse("sha256:abc123").is_none());
        let command = image_command(&id);
        assert!(command.ends_with(&format!(" -- {image}")));
        for private in [".Config", ".Env", ".Labels", ".GraphDriver"] {
            assert!(!command.contains(private));
        }
        let output = json!({"id": image, "tags": null, "size": 1234, "layers": ["sha256:layer"]});
        let details = parse_image(&id, &serde_json::to_vec(&output)?)?;
        assert_eq!(details.size_bytes(), Some(1234));
        assert!(details.tags.is_none());
        let candidate_ids = ["c".repeat(64), "d".repeat(64)];
        let listing = candidate_ids.iter().map(|id| {
            json!({"ID": id, "Names": id, "Image": "repo:latest", "State": "exited", "Status": "Exited"}).to_string()
        }).collect::<Vec<_>>().join("\n");
        let batch = super::super::parse(listing.as_bytes())?;
        assert!(
            identity_command(&batch)
                .ends_with(&format!(" -- {} {}", candidate_ids[0], candidate_ids[1]))
        );
        let exact = json!({"id": candidate_ids[0], "image": image});
        let derived = json!({"id": candidate_ids[1], "image": descendant});
        let rows = format!("{derived}\n{exact}\n");
        assert_eq!(
            parse_identities(&id, &batch, rows.as_bytes())?,
            [batch[0].id.clone()]
        );
        assert!(parse_identities(&id, &batch, exact.to_string().as_bytes()).is_err());
        assert!(parse_identities(&id, &batch, format!("{exact}\n{exact}\n").as_bytes()).is_err());
        let error = parse_image(&id, &serde_json::to_vec(&json!({"id": descendant}))?).unwrap_err();
        assert!(error.to_string().contains("selected image ID"));
        Ok(())
    }
    #[test]
    fn image_catalog_groups_tags_and_digests_by_full_id() -> Result<()> {
        let id = format!("sha256:{}", "a".repeat(64));
        let digest_only = format!("sha256:{}", "b".repeat(64));
        let bare = format!("sha256:{}", "c".repeat(64));
        let digest = format!("sha256:{}", "d".repeat(64));
        let row = |id, repository, tag, digest| serde_json::json!({ "id": id, "repository": repository, "tag": tag, "digest": digest });
        let first = row(id.as_str(), "registry:5000/tool", "latest", digest.as_str());
        let alias = row(id.as_str(), "registry:5000/tool", "stable", digest.as_str());
        let rows = [
            first.clone(),
            alias,
            first,
            row(&digest_only, "registry:5000/other", "<none>", &digest),
            row(&bare, "<none>", "<none>", "<none>"),
        ];
        let bytes = rows
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n");
        let images = parse_image_list(bytes.as_bytes())?;
        assert_eq!(images.len(), 3);
        assert_eq!(images[0].id.as_str(), id);
        assert_eq!(
            images[0].references().collect::<Vec<_>>(),
            [
                "registry:5000/tool:latest",
                "registry:5000/tool:stable",
                &format!("registry:5000/tool@{digest}"),
            ]
        );
        assert!(images[1].tags.is_empty());
        assert_eq!(images[1].digests.len(), 1);
        assert_eq!(images[2].id.as_str(), bare);
        assert!(images[2].references().next().is_none());
        let invalid = row("sha256:abc", "any", "latest", "<none>");
        assert!(parse_image_list(invalid.to_string().as_bytes()).is_err());
        Ok(())
    }
}
