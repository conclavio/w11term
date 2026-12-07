use super::{Container, ContainerId, DEADLINE, Target, valid_compose_project};
use crate::ssh::health::{
    HISTORY_INTERVAL,
    record::sample_recording_slot,
    saved::docker_usage::{Endpoint, GapReason, Reading, Recording, Report, Row, Scope, Sort},
    validate_record_duration,
};
use anyhow::{Context, Result, bail, ensure};
use chrono::{DateTime, FixedOffset, Local, Utc};
use serde::Deserialize;
use std::{
    cmp::Ordering,
    collections::{HashMap, HashSet},
};
use tokio::{
    sync::oneshot,
    time::{self, Instant},
};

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

impl ContainerUsageSnapshot {
    pub fn compare_subjects(
        &self,
        sort: Sort,
        (left_id, left_name): (&ContainerId, &str),
        (right_id, right_name): (&ContainerId, &str),
    ) -> Ordering {
        let value = |id| {
            self.readings
                .get(id)
                .and_then(|reading| sort.live_value(reading))
        };
        value(right_id)
            .cmp(&value(left_id))
            .then_with(|| left_name.cmp(right_name))
            .then_with(|| left_id.full().cmp(right_id.full()))
    }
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
        mut cancel: oneshot::Receiver<()>,
    ) -> Result<ContainerUsageSnapshot> {
        super::super::super::NETWORK.block_on(async {
            tokio::select! {
                biased;
                _ = &mut cancel => anyhow::bail!("SSH Docker container usage snapshot was canceled"),
                result = self.container_usage_snapshot(ids) => result,
            }
        })
    }

    async fn container_usage_snapshot(
        &self,
        ids: &[ContainerId],
    ) -> Result<ContainerUsageSnapshot> {
        let expected = ids.iter().map(ContainerId::full).collect::<HashSet<_>>();
        ensure!(
            (1..=CONTAINER_USAGE_LIMIT).contains(&ids.len()) && expected.len() == ids.len(),
            "Select between 1 and {CONTAINER_USAGE_LIMIT} distinct Docker containers"
        );
        let bytes = self
            .read_on_connection(
                "SSH Docker container usage snapshot",
                command(ids),
                DEADLINE,
                MAX_OUTPUT * ids.len(),
                false,
            )
            .await?;
        Ok(ContainerUsageSnapshot {
            sampled_at: Utc::now(),
            readings: parse_snapshot(&expected, &bytes)?,
        })
    }

    pub(crate) async fn capture_docker_usage(&self, scope: Scope, sort: Sort) -> Result<Report> {
        let (sampled_at, containers) = self.sample_docker_usage(&scope, sort).await?;
        Ok(Report::new(
            self.docker_usage_endpoint(),
            sampled_at,
            false,
            scope,
            sort,
            containers,
        ))
    }

    pub fn record_docker_usage_blocking(
        self,
        scope: Scope,
        sort: Sort,
        seconds: u64,
        mut cancel: tokio::sync::oneshot::Receiver<()>,
    ) -> Result<Recording> {
        crate::ssh::NETWORK.block_on(async {
            tokio::select! {
                biased;
                _ = &mut cancel => bail!("Docker usage recording canceled"),
                result = self.record_docker_usage(scope, sort, seconds) => result,
            }
        })
    }

    pub(crate) async fn record_docker_usage(
        &self,
        scope: Scope,
        sort: Sort,
        seconds: u64,
    ) -> Result<Recording> {
        validate_record_duration(seconds)?;
        let _recording = self.link.try_lock_health_recording()?;
        let start = Instant::now();
        let mut recording = Recording::new(
            self.docker_usage_endpoint(),
            scope,
            sort,
            Local::now().fixed_offset(),
            seconds,
        );
        let mut lease = self.lease.clone();
        let slots = seconds / HISTORY_INTERVAL.as_secs() + 1;
        for slot in 0..slots as u32 {
            let scheduled = start + HISTORY_INTERVAL * slot;
            if slot != 0 {
                tokio::select! {
                    biased;
                    _ = lease.changed() => bail!("The selected SSH connection closed or changed"),
                    _ = time::sleep_until(scheduled) => {}
                }
            }
            // The baseline needs both the container inventory and its stats.
            // Keep their combined read budget without extending later slots.
            let slot_budget = if slot == 0 {
                DEADLINE * 2
            } else {
                HISTORY_INTERVAL
            };
            let result = sample_recording_slot(
                scheduled + slot_budget,
                self.sample_docker_usage(&recording.scope, sort),
            )
            .await;
            ensure!(
                matches!(lease.has_changed(), Ok(false)),
                "The selected SSH connection closed or changed"
            );
            match result {
                Ok(Some((timestamp, containers))) => recording.push_capture(timestamp, containers),
                Ok(None) if slot == 0 => bail!("Taking the first Docker usage sample timed out"),
                Ok(None) => recording.push_gap(GapReason::MissedInterval),
                Err(error) if slot == 0 => {
                    return Err(error).context("Taking the first Docker usage sample");
                }
                Err(_) => recording.push_gap(GapReason::CaptureFailed),
            }
        }
        ensure!(
            matches!(lease.has_changed(), Ok(false)),
            "The selected SSH connection closed or changed"
        );
        Ok(recording)
    }

    fn docker_usage_endpoint(&self) -> Endpoint {
        let (host, user, port) = self.endpoint();
        Endpoint {
            host: host.into(),
            user: user.into(),
            port,
        }
    }

    async fn sample_docker_usage(
        &self,
        scope: &Scope,
        sort: Sort,
    ) -> Result<(DateTime<FixedOffset>, Vec<Row>)> {
        ensure!(
            scope
                .compose_project
                .as_deref()
                .is_none_or(valid_compose_project),
            "Choose a valid Docker Compose project name"
        );
        ensure!(
            scope.compose_service.as_ref().is_none_or(|service| {
                scope.compose_project.is_some() && !service.trim().is_empty()
            }),
            "A Docker Compose service requires a project and a service name"
        );
        let terms: Vec<_> = scope
            .filter
            .split_whitespace()
            .map(str::to_lowercase)
            .collect();
        let mut rows = self.containers().await?;
        rows.retain(|container| matches_scope(container, scope, &terms));
        ensure!(
            !rows.is_empty(),
            "No Docker containers match the requested scope"
        );
        ensure!(
            rows.len() <= CONTAINER_USAGE_LIMIT,
            "Filter the Docker inventory to {CONTAINER_USAGE_LIMIT} or fewer containers"
        );
        let ids: Vec<_> = rows.iter().map(|container| container.id.clone()).collect();
        let snapshot = self.container_usage_snapshot(&ids).await?;
        rows.sort_unstable_by(|left, right| {
            snapshot.compare_subjects(sort, (&left.id, &left.name), (&right.id, &right.name))
        });
        let containers = rows
            .into_iter()
            .map(|container| Row {
                id: container.id.full().into(),
                name: container.name,
                usage: snapshot.readings.get(&container.id).map(Reading::from),
            })
            .collect();
        Ok((
            snapshot.sampled_at.with_timezone(&Local).fixed_offset(),
            containers,
        ))
    }
}

fn matches_scope(container: &Container, scope: &Scope, terms: &[String]) -> bool {
    let compose = container.compose.as_ref();
    let member_matches = scope.compose_project.as_ref().is_none_or(|project| {
        compose.is_some_and(|member| {
            member.project == *project
                && scope.compose_service.as_ref().is_none_or(|service| {
                    !member.one_off && member.service.as_ref() == Some(service)
                })
        })
    });
    member_matches
        && (terms.is_empty() || {
            let (status, description) = container.inventory_labels();
            let haystack = [
                container.name.as_str(),
                container.id.full(),
                &status,
                &description,
                compose.map_or("", |member| member.project.as_str()),
            ]
            .join(" ")
            .to_lowercase();
            terms.iter().all(|term| haystack.contains(term))
        })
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
    fn usage_capture_matches_inventory_terms_and_selects_only_service_replicas() -> Result<()> {
        let mut record = json!({
            "ID": "a".repeat(64), "Names": "gateway-1", "Image": "nginx:latest",
            "State": "running", "Status": "Up 1 minute", "Ports": "443/tcp",
            "ComposeProject": "edge", "ComposeService": "gateway", "ComposeOneOff": "False"
        });
        let first = record.to_string();
        record["ID"] = json!("b".repeat(64));
        record["Names"] = json!("gateway-task");
        record["ComposeOneOff"] = json!("True");
        let rows = super::super::parse(format!("{first}\n{record}").as_bytes())?;
        let terms = ["nginx", "443/tcp"].map(str::to_owned);
        let mut scope = Scope {
            compose_project: Some("edge".into()),
            ..Scope::default()
        };
        assert!(rows.iter().all(|row| matches_scope(row, &scope, &terms)));
        scope.compose_service = Some("gateway".into());
        let matches: Vec<_> = rows
            .iter()
            .filter(|row| matches_scope(row, &scope, &terms))
            .map(|row| row.name.as_str())
            .collect();
        assert_eq!(matches, ["gateway-1"]);
        assert!(!matches_scope(&rows[0], &scope, &["alpine".into()]));
        Ok(())
    }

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
