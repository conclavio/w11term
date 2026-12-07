use super::{DockerVolumeName, Target, disk_usage::size_order, triage};
use anyhow::{Context, Result, ensure};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use std::{collections::HashSet, time::Duration};
use tokio::sync::oneshot;

const FORMAT: &str = include_str!("volume_disk_usage.gotmpl");
const HEADER: &str = "w11term-docker-volume-disk-v1";
const DEADLINE: Duration = Duration::from_secs(20);
const MAX_BYTES: usize = 2 * 1024 * 1024;
const MAX_VOLUMES: usize = 4096;

#[derive(Debug)]
pub struct DockerVolumeDiskUsage {
    pub sampled: DateTime<Utc>,
    pub rows: Vec<VolumeDiskRow>,
}

#[derive(Debug)]
pub struct VolumeDiskRow {
    pub name: DockerVolumeName,
    pub driver: String,
    pub size: Option<String>,
    pub references: Option<u64>,
}

#[derive(Deserialize)]
struct WireRow {
    name: String,
    driver: String,
    size: String,
    references: String,
}

impl Target {
    pub fn docker_volume_disk_usage_blocking(
        self,
        canceled: oneshot::Receiver<()>,
    ) -> Result<DockerVolumeDiskUsage> {
        let format: String = FORMAT.lines().map(str::trim).collect();
        let command = format!(
            "LC_ALL=C docker system df --verbose --format {}",
            triage::quote(&format)
        );
        let bytes = self.read_blocking(
            "SSH Docker volume disk usage",
            command,
            DEADLINE,
            MAX_BYTES,
            canceled,
        )?;
        Ok(DockerVolumeDiskUsage {
            rows: parse(&bytes)?,
            sampled: Utc::now(),
        })
    }
}

fn parse(bytes: &[u8]) -> Result<Vec<VolumeDiskRow>> {
    let output = std::str::from_utf8(bytes).context("Docker volume disk usage is not UTF-8")?;
    let mut lines = output.lines();
    ensure!(
        lines.next() == Some(HEADER),
        "Docker did not return the volume disk usage list"
    );
    let mut seen = HashSet::new();
    let mut rows = Vec::new();
    for line in lines.filter(|line| !line.trim().is_empty()) {
        ensure!(
            rows.len() < MAX_VOLUMES,
            "Too many Docker volumes in the disk usage list"
        );
        let record: WireRow =
            serde_json::from_str(line).context("Invalid Docker volume disk usage row")?;
        let name = DockerVolumeName::parse(&record.name).context("Invalid Docker volume name")?;
        ensure!(seen.insert(name.clone()), "Duplicate Docker volume name");
        ensure!(
            !record.driver.trim().is_empty(),
            "Docker did not report a volume driver"
        );
        let size = size_order(&record.size).context("Invalid Docker volume size")?;
        let references = match record.references.trim() {
            "N/A" | "-1" => None,
            count => Some(
                count
                    .parse()
                    .context("Invalid Docker volume reference count")?,
            ),
        };
        rows.push((
            size,
            VolumeDiskRow {
                name,
                driver: record.driver,
                size: size.map(|_| record.size),
                references,
            },
        ));
    }
    rows.sort_by(|(left_size, left), (right_size, right)| {
        right_size
            .unwrap_or(-1.0)
            .total_cmp(&left_size.unwrap_or(-1.0))
            .then_with(|| left.name.as_str().cmp(right.name.as_str()))
    });
    Ok(rows.into_iter().map(|(_, row)| row).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn ranks_by_size_and_keeps_missing_references_distinct_from_zero() -> Result<()> {
        let records = [
            json!({"name":"edge_data","driver":"local","size":"900MB","references":"2"}),
            json!({"name":"spare_data","driver":"local","size":"1.25GB","references":"0"}),
            json!({"name":"unknown_data","driver":"local","size":"-1B","references":"-1"}),
        ]
        .map(|row| row.to_string());
        let output = format!("{HEADER}\n{}\n", records.join("\n"));
        let rows = parse(output.as_bytes())?;
        assert_eq!(
            rows.iter().map(|row| row.name.as_str()).collect::<Vec<_>>(),
            ["spare_data", "edge_data", "unknown_data"]
        );
        assert_eq!(rows[0].references, Some(0));
        assert_eq!(rows[0].size.as_deref(), Some("1.25GB"));
        assert_eq!(rows[1].references, Some(2));
        assert_eq!(rows[2].size, None);
        assert_eq!(rows[2].references, None);
        assert!(parse(HEADER.as_bytes())?.is_empty());
        assert!(parse(b"").is_err());
        assert!(parse(format!("{output}{}\n", records[0]).as_bytes()).is_err());
        assert!(parse(output.replace("edge_data", "/edge_data").as_bytes()).is_err());
        Ok(())
    }
}
