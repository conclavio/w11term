use super::{DockerImageId, Target, disk_usage::size_order, triage};
use anyhow::{Context, Result, ensure};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use std::{collections::HashSet, time::Duration};
use tokio::sync::oneshot;

const FORMAT: &str = include_str!("image_disk_usage.gotmpl");
const HEADER: &str = "w11term-docker-image-disk-v1";
const DEADLINE: Duration = Duration::from_secs(20);
const MAX_BYTES: usize = 2 * 1024 * 1024;
const MAX_IMAGES: usize = 4096;

#[derive(Debug)]
pub struct DockerImageDiskUsage {
    pub sampled: DateTime<Utc>,
    pub rows: Vec<ImageDiskRow>,
}

#[derive(Debug)]
pub struct ImageDiskRow {
    pub id: DockerImageId,
    pub name: String,
    pub size: Option<String>,
    pub shared: Option<String>,
    pub unique: Option<String>,
    pub containers: Option<u64>,
}

#[derive(Deserialize)]
struct WireRow {
    id: String,
    repository: String,
    tag: String,
    size: String,
    shared: String,
    unique: String,
    containers: String,
}

impl Target {
    pub fn docker_image_disk_usage_blocking(
        self,
        canceled: oneshot::Receiver<()>,
    ) -> Result<DockerImageDiskUsage> {
        let format: String = FORMAT.lines().map(str::trim).collect();
        let command = format!(
            "LC_ALL=C docker system df --verbose --format {}",
            triage::quote(&format)
        );
        let bytes = self.read_blocking(
            "SSH Docker image disk usage",
            command,
            DEADLINE,
            MAX_BYTES,
            canceled,
        )?;
        Ok(DockerImageDiskUsage {
            rows: parse(&bytes)?,
            sampled: Utc::now(),
        })
    }
}

fn parse(bytes: &[u8]) -> Result<Vec<ImageDiskRow>> {
    let output = std::str::from_utf8(bytes).context("Docker image disk usage is not UTF-8")?;
    let mut lines = output.lines();
    ensure!(
        lines.next() == Some(HEADER),
        "Docker did not return the image disk usage list"
    );
    let mut seen = HashSet::new();
    let mut rows = Vec::new();
    for line in lines.filter(|line| !line.trim().is_empty()) {
        ensure!(
            rows.len() < MAX_IMAGES,
            "Too many Docker images in the disk usage list"
        );
        let record: WireRow =
            serde_json::from_str(line).context("Invalid Docker image disk usage row")?;
        let id =
            DockerImageId::parse(&record.id).context("Docker did not report a full image ID")?;
        ensure!(seen.insert(id.clone()), "Duplicate Docker image ID");
        let unique = size_order(&record.unique).context("Invalid Docker unique image size")?;
        let total = size_order(&record.size).context("Invalid Docker total image size")?;
        let shared = size_order(&record.shared).context("Invalid Docker shared image size")?;
        let name = match (record.repository.as_str(), record.tag.as_str()) {
            ("" | "<none>", _) => {
                format!("Untagged image {}", &id.as_str()["sha256:".len()..][..12])
            }
            (repository, "" | "<none>") => repository.to_owned(),
            (repository, tag) => format!("{repository}:{tag}"),
        };
        let containers = if record.containers == "N/A" {
            None
        } else {
            Some(
                record
                    .containers
                    .parse()
                    .context("Invalid Docker image container count")?,
            )
        };
        rows.push((
            unique,
            ImageDiskRow {
                id,
                name,
                size: total.map(|_| record.size),
                shared: shared.map(|_| record.shared),
                unique: unique.map(|_| record.unique),
                containers,
            },
        ));
    }
    rows.sort_by(|(left_size, left), (right_size, right)| {
        right_size
            .unwrap_or(-1.0)
            .total_cmp(&left_size.unwrap_or(-1.0))
            .then_with(|| left.name.cmp(&right.name))
            .then_with(|| left.id.as_str().cmp(right.id.as_str()))
    });
    Ok(rows.into_iter().map(|(_, row)| row).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn ranks_by_unique_bytes_and_preserves_unknown_and_untagged_images() -> Result<()> {
        let a = format!("sha256:{}", "a".repeat(64));
        let b = format!("sha256:{}", "b".repeat(64));
        let c = format!("sha256:{}", "c".repeat(64));
        let records = [
            json!({"id":a,"repository":"dev/app","tag":"prod","size":"12GB","shared":"11.1GB","unique":"900MB","containers":"7"}),
            json!({"id":b,"repository":"<none>","tag":"<none>","size":"1.25GB","shared":"0B","unique":"1.25GB","containers":"0"}),
            json!({"id":c,"repository":"dev/base","tag":"<none>","size":"3GB","shared":"N/A","unique":"N/A","containers":"N/A"}),
        ].map(|row| row.to_string());
        let output = format!("{HEADER}\n{}\n", records.join("\n"));
        let rows = parse(output.as_bytes())?;
        assert_eq!(
            rows.iter().map(|row| row.id.as_str()).collect::<Vec<_>>(),
            [b.as_str(), a.as_str(), c.as_str()]
        );
        assert_eq!(rows[0].name, "Untagged image bbbbbbbbbbbb");
        assert_eq!(rows[1].name, "dev/app:prod");
        assert_eq!(rows[1].containers, Some(7));
        assert_eq!(rows[1].shared.as_deref(), Some("11.1GB"));
        assert_eq!(rows[2].name, "dev/base");
        assert_eq!(rows[2].unique, None);
        assert_eq!(rows[2].containers, None);
        assert!(parse(HEADER.as_bytes())?.is_empty());
        assert!(parse(b"").is_err());
        assert!(parse(format!("{output}{}\n", records[0]).as_bytes()).is_err());
        assert!(parse(output.replace(&a, "sha256:aabbcc").as_bytes()).is_err());
        Ok(())
    }
}
