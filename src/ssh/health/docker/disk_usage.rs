use super::Target;
use anyhow::{Context, Result, ensure};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use std::{collections::HashSet, time::Duration};
use tokio::sync::oneshot;

const COMMAND: &str = "LC_ALL=C docker system df --format '{{json .}}'";
const DEADLINE: Duration = Duration::from_secs(20);
const MAX_BYTES: usize = 8192;

#[derive(Debug)]
pub struct DockerDiskUsage {
    pub sampled: DateTime<Utc>,
    pub rows: Vec<DiskUsageRow>,
}

#[derive(Debug)]
pub struct DiskUsageRow {
    pub category: String,
    pub total: usize,
    pub active: usize,
    pub size: String,
    pub reclaimable: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct WireRow {
    #[serde(rename = "Type")]
    category: String,
    total_count: String,
    active: String,
    size: String,
    reclaimable: String,
}

impl Target {
    pub fn docker_disk_usage_blocking(
        self,
        canceled: oneshot::Receiver<()>,
    ) -> Result<DockerDiskUsage> {
        let bytes = self.read_blocking(
            "SSH Docker disk usage",
            COMMAND.to_owned(),
            DEADLINE,
            MAX_BYTES,
            canceled,
        )?;
        let rows = parse(&bytes)?;
        Ok(DockerDiskUsage {
            sampled: Utc::now(),
            rows,
        })
    }
}

fn parse(bytes: &[u8]) -> Result<Vec<DiskUsageRow>> {
    let records = std::str::from_utf8(bytes).context("Docker disk usage is not UTF-8")?;
    let mut categories = HashSet::new();
    let mut rows = Vec::new();
    for line in records.lines().filter(|line| !line.trim().is_empty()) {
        let record: WireRow =
            serde_json::from_str(line).context("Invalid Docker disk usage row")?;
        ensure!(
            [&record.category, &record.size, &record.reclaimable]
                .iter()
                .all(|field| !field.trim().is_empty()
                    && field.len() <= 80
                    && field.is_ascii()
                    && !field.bytes().any(|byte| byte.is_ascii_control())),
            "Invalid Docker disk usage label or size"
        );
        ensure!(
            categories.insert(record.category.clone()),
            "Docker returned a repeated disk usage category"
        );
        let total = record
            .total_count
            .parse()
            .context("Invalid Docker total count")?;
        let active = record
            .active
            .parse()
            .context("Invalid Docker active count")?;
        ensure!(
            active <= total,
            "Docker reported more active entries than total entries"
        );
        rows.push(DiskUsageRow {
            category: record.category,
            total,
            active,
            size: record.size,
            reclaimable: record.reclaimable,
        });
    }
    ensure!(
        ["Images", "Containers", "Local Volumes"]
            .iter()
            .all(|category| categories.contains(*category)),
        "Docker did not return the complete disk usage summary"
    );
    Ok(rows)
}

// Docker's sizes are rounded decimal quantities. Use them for order and keep the original text.
pub(super) fn size_order(value: &str) -> Option<Option<f64>> {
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

    const SUMMARY: &str = r#"{"Type":"Images","TotalCount":"12","Active":"3","Size":"9.1GB","Reclaimable":"6.2GB (68%)"}
{"Type":"Containers","TotalCount":"4","Active":"1","Size":"150MB","Reclaimable":"140MB (93%)"}
{"Type":"Local Volumes","TotalCount":"2","Active":"2","Size":"10GB","Reclaimable":"0B (0%)"}
{"Type":"Build Cache","TotalCount":"0","Active":"0","Size":"0B","Reclaimable":"0B"}"#;

    #[test]
    fn keeps_docker_sizes_and_rejects_incomplete_or_ambiguous_summaries() -> Result<()> {
        let rows = parse(SUMMARY.as_bytes())?;
        assert_eq!(rows.len(), 4);
        assert_eq!((rows[0].total, rows[0].active), (12, 3));
        assert_eq!(rows[0].reclaimable, "6.2GB (68%)");
        assert_eq!(rows[3].size, "0B");

        let without_cache = SUMMARY.lines().take(3).collect::<Vec<_>>().join("\n");
        assert_eq!(parse(without_cache.as_bytes())?.len(), 3);
        assert!(parse(b"").is_err());
        assert!(parse(SUMMARY.lines().last().unwrap().as_bytes()).is_err());
        assert!(
            parse(format!("{SUMMARY}\n{}", SUMMARY.lines().next().unwrap()).as_bytes()).is_err()
        );
        assert!(
            parse(
                SUMMARY
                    .replace(r#""Active":"3""#, r#""Active":"13""#)
                    .as_bytes()
            )
            .is_err()
        );
        Ok(())
    }
}
