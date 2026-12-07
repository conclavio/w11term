use super::{Target, disk_usage::size_order, triage};
use anyhow::{Context, Result, ensure};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use std::{collections::HashSet, time::Duration};
use tokio::sync::oneshot;

const FORMAT: &str = include_str!("build_cache_disk_usage.gotmpl");
const HEADER: &str = "w11term-docker-build-cache-disk-v1";
const DEADLINE: Duration = Duration::from_secs(20);
const MAX_BYTES: usize = 2 * 1024 * 1024;
const MAX_RECORDS: usize = 4096;

#[derive(Debug)]
pub struct DockerBuildCacheDiskUsage {
    pub sampled: DateTime<Utc>,
    pub rows: Vec<BuildCacheDiskRow>,
}

#[derive(Debug)]
pub struct BuildCacheDiskRow {
    pub id: String,
    pub kind: String,
    pub size: Option<String>,
    pub in_use: bool,
    pub shared: bool,
    pub uses: u64,
    pub last_used: Option<DateTime<Utc>>,
}

#[derive(Deserialize)]
struct WireRow {
    id: String,
    kind: String,
    size: String,
    in_use: String,
    shared: String,
    uses: String,
    last_used_at: String,
}

impl Target {
    pub fn docker_build_cache_disk_usage_blocking(
        self,
        canceled: oneshot::Receiver<()>,
    ) -> Result<DockerBuildCacheDiskUsage> {
        let format: String = FORMAT.lines().map(str::trim).collect();
        let command = format!(
            "LC_ALL=C docker system df --verbose --format {}",
            triage::quote(&format)
        );
        let bytes = self.read_blocking(
            "SSH Docker build cache disk usage",
            command,
            DEADLINE,
            MAX_BYTES,
            canceled,
        )?;
        Ok(DockerBuildCacheDiskUsage {
            rows: parse(&bytes)?,
            sampled: Utc::now(),
        })
    }
}

fn parse(bytes: &[u8]) -> Result<Vec<BuildCacheDiskRow>> {
    let output =
        std::str::from_utf8(bytes).context("Docker build cache disk usage is not UTF-8")?;
    let mut lines = output.lines();
    ensure!(
        lines.next() == Some(HEADER),
        "Docker did not return the build cache disk usage list"
    );
    let mut seen = HashSet::new();
    let mut rows = Vec::new();
    for line in lines.filter(|line| !line.trim().is_empty()) {
        ensure!(
            rows.len() < MAX_RECORDS,
            "Too many Docker build cache records"
        );
        let record: WireRow =
            serde_json::from_str(line).context("Invalid Docker build cache record")?;
        let in_use = record
            .in_use
            .parse::<bool>()
            .context("Invalid Docker build cache state")?;
        // Docker's display formatter appends '*' to IDs of records in use.
        let id = if in_use {
            record.id.strip_suffix('*').unwrap_or(&record.id)
        } else {
            &record.id
        };
        ensure!(
            !id.is_empty()
                && id.len() <= 256
                && id
                    .bytes()
                    .all(|byte| byte.is_ascii_graphic() && byte != b'*'),
            "Invalid Docker build cache ID"
        );
        ensure!(
            seen.insert(id.to_owned()),
            "Duplicate Docker build cache ID"
        );
        let size = size_order(&record.size).context("Invalid Docker build cache size")?;
        rows.push((
            size,
            BuildCacheDiskRow {
                id: id.to_owned(),
                kind: record.kind,
                size: size.map(|_| record.size),
                in_use,
                shared: record
                    .shared
                    .parse()
                    .context("Invalid Docker build cache shared flag")?,
                uses: record
                    .uses
                    .parse()
                    .context("Invalid Docker build cache usage count")?,
                last_used: parse_last_used(&record.last_used_at),
            },
        ));
    }
    rows.sort_by(|(left_size, left), (right_size, right)| {
        right_size
            .unwrap_or(-1.0)
            .total_cmp(&left_size.unwrap_or(-1.0))
            .then_with(|| left.id.cmp(&right.id))
    });
    Ok(rows.into_iter().map(|(_, row)| row).collect())
}

fn parse_last_used(value: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(value)
        .or_else(|_| {
            // Go formats date, time, numeric offset, then a zone name. The offset is authoritative.
            let end = value
                .match_indices(' ')
                .nth(2)
                .map_or(value.len(), |(end, _)| end);
            DateTime::parse_from_str(&value[..end], "%Y-%m-%d %H:%M:%S%.f %z")
        })
        .ok()
        .map(|time| time.to_utc())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn sorts_records_and_preserves_flags_counts_and_last_used_offsets() -> Result<()> {
        let records = [
            json!({"id":"shared-small","kind":"source.local","size":"900MB","in_use":"false","shared":"true","uses":"2","last_used_at":"2026-01-01 00:05:00.001020300 +0530 IST"}),
            json!({"id":"active-big*","kind":"regular","size":"1.25GB","in_use":"true","shared":"false","uses":"1","last_used_at":""}),
            json!({"id":"unknown-size","kind":"exec.cachemount","size":"-1B","in_use":"false","shared":"false","uses":"0","last_used_at":""}),
        ].map(|row| row.to_string());
        let output = format!("{HEADER}\n{}\n", records.join("\n"));
        let rows = parse(output.as_bytes())?;
        assert_eq!(
            rows.iter().map(|row| row.id.as_str()).collect::<Vec<_>>(),
            ["active-big", "shared-small", "unknown-size"]
        );
        assert!(rows[0].in_use);
        assert_eq!(rows[0].last_used, None);
        assert!(rows[1].shared);
        assert_eq!(rows[1].uses, 2);
        assert_eq!(
            rows[1].last_used.unwrap().to_rfc3339(),
            "2025-12-31T18:35:00.001020300+00:00"
        );
        assert_eq!(rows[2].size, None);
        assert!(parse(HEADER.as_bytes())?.is_empty());
        assert!(parse(b"").is_err());
        assert!(parse(format!("{output}{}\n", records[0]).as_bytes()).is_err());
        Ok(())
    }
}
