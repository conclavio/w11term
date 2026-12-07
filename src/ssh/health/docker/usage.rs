use super::{ContainerId, DEADLINE, Target};
use anyhow::{Context, Result, ensure};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use tokio::sync::oneshot;

const MAX_OUTPUT: usize = 8 * 1024;
const COMMAND: &str =
    "LC_ALL=C docker container stats --no-stream --no-trunc --format '{{json .}}' --";
pub const CONTAINER_USAGE_LIMIT: usize = 32;

#[derive(Debug, Deserialize)]
pub struct ContainerUsage {
    #[serde(rename = "ID")]
    id: String,
    #[serde(rename = "CPUPerc")]
    pub cpu: String,
    #[serde(rename = "MemUsage")]
    pub memory: String,
    #[serde(rename = "MemPerc")]
    pub memory_percent: String,
    #[serde(rename = "NetIO")]
    pub network: String,
    #[serde(rename = "BlockIO")]
    pub block_io: String,
    #[serde(rename = "PIDs")]
    pub pids: String,
}

impl ContainerUsage {
    pub fn cpu_basis_points(&self) -> Option<u64> {
        basis_points(&self.cpu)
    }

    pub fn memory_basis_points(&self) -> Option<u64> {
        basis_points(&self.memory_percent)
    }

    pub fn memory_used_bytes(&self) -> Option<u64> {
        let (used, _) = self.memory.split_once('/')?;
        let used = used.trim();
        let split = used.find(|ch: char| ch.is_ascii_alphabetic())?;
        let (amount, unit) = used.split_at(split);
        let power = ["B", "KiB", "MiB", "GiB", "TiB", "PiB", "EiB"]
            .iter()
            .position(|&suffix| suffix == unit)?;
        let bytes = amount.parse::<f64>().ok()? * (1_u64 << (10 * power)) as f64;
        (bytes >= 0.0 && bytes < u64::MAX as f64).then(|| bytes.round() as u64)
    }

    fn available(&self) -> bool {
        // Stopped containers can return zeroes for all counters. The missing
        // memory limit distinguishes those rows from a running Linux container.
        !matches!(self.memory.as_str(), "0B / 0B" | "-- / --" | "--" | "")
    }
}

pub struct ContainerUsageSnapshot {
    pub sampled_at: DateTime<Utc>,
    pub readings: HashMap<ContainerId, ContainerUsage>,
}

impl Target {
    pub fn container_usage_blocking(
        self,
        id: ContainerId,
        cancel: oneshot::Receiver<()>,
    ) -> Result<Option<ContainerUsage>> {
        let bytes = self.read_blocking(
            "SSH Docker container usage",
            command(std::slice::from_ref(&id)),
            DEADLINE,
            MAX_OUTPUT,
            cancel,
        )?;
        parse(&id, &bytes)
    }

    pub fn container_usage_snapshot_blocking(
        self,
        ids: &[ContainerId],
        cancel: oneshot::Receiver<()>,
    ) -> Result<ContainerUsageSnapshot> {
        let expected = ids.iter().map(ContainerId::full).collect::<HashSet<_>>();
        ensure!(
            (1..=CONTAINER_USAGE_LIMIT).contains(&ids.len()) && expected.len() == ids.len(),
            "Select between 1 and {CONTAINER_USAGE_LIMIT} distinct Docker containers"
        );
        let bytes = self.read_blocking(
            "SSH Docker container usage snapshot",
            command(ids),
            DEADLINE,
            MAX_OUTPUT * ids.len(),
            cancel,
        )?;
        Ok(ContainerUsageSnapshot {
            sampled_at: Utc::now(),
            readings: parse_snapshot(&expected, &bytes)?,
        })
    }
}

fn command(ids: &[ContainerId]) -> String {
    let ids = ids
        .iter()
        .map(ContainerId::full)
        .collect::<Vec<_>>()
        .join(" ");
    format!("{COMMAND} {ids}")
}

fn parse(id: &ContainerId, bytes: &[u8]) -> Result<Option<ContainerUsage>> {
    let reading: ContainerUsage =
        serde_json::from_slice(bytes).context("Invalid Docker usage reading")?;
    ensure!(
        reading.id == id.full(),
        "Docker no longer reports the selected container ID"
    );
    Ok(reading.available().then_some(reading))
}

fn parse_snapshot(
    expected: &HashSet<&str>,
    bytes: &[u8],
) -> Result<HashMap<ContainerId, ContainerUsage>> {
    let mut seen = HashSet::new();
    let mut readings = HashMap::new();
    for line in std::str::from_utf8(bytes)
        .context("Invalid Docker usage output")?
        .lines()
    {
        if line.trim().is_empty() {
            continue;
        }
        let reading: ContainerUsage =
            serde_json::from_str(line).context("Invalid Docker usage reading")?;
        ensure!(
            expected.contains(reading.id.as_str()) && seen.insert(reading.id.clone()),
            "Docker returned an unexpected or duplicate container ID in the usage snapshot"
        );
        if reading.available() {
            readings.insert(ContainerId::parse(reading.id.clone())?, reading);
        }
    }
    Ok(readings)
}

fn basis_points(percent: &str) -> Option<u64> {
    let percent = percent.trim().strip_suffix('%')?;
    let (whole, fraction) = percent.split_once('.').unwrap_or((percent, ""));
    let whole = whole.parse::<u64>().ok()?.checked_mul(100)?;
    let fraction = match fraction.as_bytes() {
        [] => 0,
        [tens @ b'0'..=b'9'] => u64::from(tens - b'0') * 10,
        [tens @ b'0'..=b'9', ones @ b'0'..=b'9'] => {
            u64::from(tens - b'0') * 10 + u64::from(ones - b'0')
        }
        _ => return None,
    };
    whole.checked_add(fraction)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn requires_one_full_matching_id_and_distinguishes_inactivity_from_idle() -> Result<()> {
        let id = ContainerId::parse("a".repeat(64))?;
        assert_eq!(
            command(std::slice::from_ref(&id)),
            format!(
                "LC_ALL=C docker container stats --no-stream --no-trunc --format '{{{{json .}}}}' -- {}",
                id.full()
            )
        );
        let mut output = json!({
            "ID": id.full(), "CPUPerc": "0.00%", "MemUsage": "32MiB / 256MiB",
            "MemPerc": "12.50%", "NetIO": "0B / 0B", "BlockIO": "0B / 0B", "PIDs": "3",
        });
        let reading = parse(&id, &serde_json::to_vec(&output)?)?.unwrap();
        assert_eq!(reading.cpu, "0.00%");
        assert_eq!(reading.memory, "32MiB / 256MiB");
        for unavailable in ["0B / 0B", "-- / --"] {
            output["MemUsage"] = json!(unavailable);
            assert!(parse(&id, &serde_json::to_vec(&output)?)?.is_none());
        }
        let single = output.to_string();
        assert!(parse(&id, format!("{single}\n{single}").as_bytes()).is_err());
        output["ID"] = json!("b".repeat(64));
        assert!(parse(&id, &serde_json::to_vec(&output)?).is_err());
        Ok(())
    }

    #[test]
    fn ranks_docker_units_and_discards_unreported_rows_without_mixing_ids() -> Result<()> {
        let first = ContainerId::parse("a".repeat(64))?;
        let stopped = ContainerId::parse("b".repeat(64))?;
        let absent = ContainerId::parse("c".repeat(64))?;
        let ids = [first.full(), stopped.full(), absent.full()]
            .into_iter()
            .collect();
        let running = json!({
            "ID": first.full(), "CPUPerc": "218.75%", "MemUsage": "1.25GiB / 4GiB",
            "MemPerc": "31.25%", "NetIO": "--", "BlockIO": "--", "PIDs": "3",
        });
        let stopped_row = json!({
            "ID": stopped.full(), "CPUPerc": "0.00%", "MemUsage": "0B / 0B",
            "MemPerc": "0.00%", "NetIO": "--", "BlockIO": "--", "PIDs": "0",
        });
        let readings = parse_snapshot(&ids, format!("{stopped_row}\n{running}\n").as_bytes())?;
        assert_eq!(readings.len(), 1);
        let reading = &readings[&first];
        assert_eq!(reading.cpu_basis_points(), Some(21_875));
        assert_eq!(reading.memory_basis_points(), Some(3_125));
        assert_eq!(reading.memory_used_bytes(), Some(1_342_177_280));
        assert!(parse_snapshot(&ids, format!("{stopped_row}\n{stopped_row}").as_bytes()).is_err());
        let mut extra = running;
        extra["ID"] = json!("d".repeat(64));
        assert!(parse_snapshot(&ids, extra.to_string().as_bytes()).is_err());
        for value in ["--", "-1.00%", "NaN%", "1.0.0%", "18446744073709551615%"] {
            assert_eq!(basis_points(value), None, "{value}");
        }
        assert_eq!(basis_points("0.0%"), Some(0));
        assert_eq!(basis_points("8%"), Some(800));
        Ok(())
    }
}
