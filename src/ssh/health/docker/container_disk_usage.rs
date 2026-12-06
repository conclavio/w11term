use super::{ContainerId, MAX_CONTAINERS, Target, triage};
use anyhow::{Context, Result, ensure};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use std::{collections::HashSet, time::Duration};
use tokio::sync::oneshot;

const FORMAT: &str = include_str!("container_disk_usage.gotmpl");
const HEADER: &str = "w11term-docker-container-disk-v1";
const DEADLINE: Duration = Duration::from_secs(20);
const MAX_BYTES: usize = 2 * 1024 * 1024;

#[derive(Debug)]
pub struct DockerContainerDiskUsage {
    pub sampled: DateTime<Utc>,
    pub rows: Vec<ContainerDiskRow>,
}

#[derive(Debug)]
pub struct ContainerDiskRow {
    pub id: ContainerId,
    pub name: String,
    pub image: String,
    pub state: String,
    pub status: String,
    pub size: Option<String>,
}

#[derive(Deserialize)]
struct WireRow {
    id: String,
    name: String,
    image: String,
    state: String,
    status: String,
    size: String,
}

impl Target {
    pub fn docker_container_disk_usage_blocking(
        self,
        canceled: oneshot::Receiver<()>,
    ) -> Result<DockerContainerDiskUsage> {
        let format: String = FORMAT.lines().map(str::trim).collect();
        let command = format!(
            "LC_ALL=C docker system df --verbose --format {}",
            triage::quote(&format)
        );
        let bytes = self.read_blocking(
            "SSH Docker container disk usage",
            command,
            DEADLINE,
            MAX_BYTES,
            canceled,
        )?;
        let rows = parse(&bytes)?;
        Ok(DockerContainerDiskUsage {
            sampled: Utc::now(),
            rows,
        })
    }
}

fn parse(bytes: &[u8]) -> Result<Vec<ContainerDiskRow>> {
    let output = std::str::from_utf8(bytes).context("Docker container disk usage is not UTF-8")?;
    let mut lines = output.lines();
    ensure!(
        lines.next() == Some(HEADER),
        "Docker did not return the container disk usage list"
    );
    let mut seen = HashSet::new();
    let mut rows = Vec::new();
    for line in lines.filter(|line| !line.trim().is_empty()) {
        ensure!(
            rows.len() < MAX_CONTAINERS,
            "Too many Docker containers in the disk usage list"
        );
        let record: WireRow =
            serde_json::from_str(line).context("Invalid Docker container disk usage row")?;
        let id = ContainerId::parse(record.id)?;
        ensure!(seen.insert(id.clone()), "Duplicate Docker container ID");
        let bytes = size_order(&record.size).context("Invalid Docker writable-layer size")?;
        let name = if record.name.is_empty() {
            id.full()[..12].into()
        } else {
            record.name
        };
        rows.push((
            bytes,
            ContainerDiskRow {
                id,
                name,
                image: record.image,
                state: record.state,
                status: record.status,
                size: bytes.map(|_| record.size),
            },
        ));
    }
    rows.sort_by(|(left_size, left), (right_size, right)| {
        right_size
            .unwrap_or(-1.0)
            .total_cmp(&left_size.unwrap_or(-1.0))
            .then_with(|| left.name.cmp(&right.name))
            .then_with(|| left.id.full().cmp(right.id.full()))
    });
    Ok(rows.into_iter().map(|(_, row)| row).collect())
}

// Docker's sizes are rounded decimal quantities. Use them for order and keep the original text.
fn size_order(value: &str) -> Option<Option<f64>> {
    let value = value.trim();
    if value == "N/A" || value == "-1B" || value == "-1 B" {
        return Some(None);
    }
    let split = value
        .trim_end_matches(|c: char| c.is_ascii_alphabetic())
        .len();
    let (number, unit) = value.split_at(split);
    let scale = match unit {
        "B" => 1.0,
        "kB" | "KB" => 1e3,
        "MB" => 1e6,
        "GB" => 1e9,
        "TB" => 1e12,
        "PB" => 1e15,
        "EB" => 1e18,
        _ => return None,
    };
    let bytes = number.trim_end().parse::<f64>().ok()? * scale;
    (bytes.is_finite() && bytes >= 0.0).then_some(Some(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn ranks_decimal_sizes_and_keeps_unavailable_rows_below_zero() -> Result<()> {
        let entries = [
            ("a", "900 MB"),
            ("b", "1.25GB"),
            ("c", "-1B"),
            ("d", "0B"),
            ("e", "1e+03kB"),
        ];
        let wire = entries.iter().map(|(name, size)| {
            json!({"id":name.repeat(64),"name":name,"image":"alpine","state":"exited","status":"Exited (0)","size":size}).to_string()
        }).collect::<Vec<_>>();
        let output = format!("{HEADER}\n{}\n", wire.join("\n"));
        let rows = parse(output.as_bytes())?;
        assert_eq!(
            rows.iter().map(|row| row.name.as_str()).collect::<Vec<_>>(),
            ["b", "a", "e", "d", "c"]
        );
        assert_eq!(rows[0].size.as_deref(), Some("1.25GB"));
        assert_eq!(rows[4].size, None);
        assert!(parse(HEADER.as_bytes())?.is_empty());
        assert!(parse(b"").is_err());
        assert!(parse(format!("{output}{}\n", wire[0]).as_bytes()).is_err());
        assert!(parse(output.replace("1.25GB", "1.25GB (virtual 9GB)").as_bytes()).is_err());
        Ok(())
    }
}
